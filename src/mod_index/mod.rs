mod memory;
mod resolver;
pub mod thunderstore;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use anyhow::{Context as _, Result};
use async_compression::tokio::bufread::GzipDecoder;
use futures_util::{StreamExt as _, TryStreamExt as _};
use manderrow_types::mods::{ArchivedModRef, ModId, ModRef};
use rkyv_intern::Interner;
use slog::{debug, info, trace};
use crate::app::AppHandle;
use tokio::io::AsyncReadExt;
use tokio::select;
use tokio::sync::{Mutex, RwLock, RwLockReadGuard};
use url::Url;

use crate::games::{games, games_by_id};
use crate::tasks::{self, TaskBuilder};
use crate::util::http::ResponseExt;
use crate::util::search::{Score, SortOption};
use crate::util::{search, Progress};
use crate::Reqwest;

use memory::{MemoryModIndexChunk, ModPosition};

pub use memory::MemoryModIndex;
pub use resolver::{parse_dependencies, BEP_IN_EX_PACK};

const MAX_CHUNKS_IN_FLIGHT: usize = 4;

#[derive(Default)]
struct ModIndex {
    data: RwLock<MemoryModIndex>,
    refresh_lock: Mutex<()>,
    pub progress: Progress,
}

static MOD_INDEXES: LazyLock<HashMap<&'static str, ModIndex>> = LazyLock::new(|| {
    let Ok(games) = games() else {
        return HashMap::new();
    };
    games
        .iter()
        .map(|game| (&*game.thunderstore_url, ModIndex::default()))
        .collect()
});

pub async fn fetch_mod_index(
    app: Option<&AppHandle>,
    reqwest: &Reqwest,
    game: &str,
    refresh: bool,
    task_id: Option<tasks::Id>,
) -> Result<()> {
    let log = slog_scope::logger();

    let game = *games_by_id()?.get(game).context("No such game")?;
    let mod_index = MOD_INDEXES.get(&*game.thunderstore_url).unwrap();

    // TODO: document when chunks can be empty
    if refresh
        || mod_index
            .data
            .try_read()
            .map(|data| data.is_empty())
            .unwrap_or(true)
    {
        TaskBuilder::with_id(task_id.unwrap_or_else(tasks::allocate_task), format!("Fetch mod index for {}", game.id))
            .progress_unit(tasks::ProgressUnit::Bytes)
            .run_with_handle(app, |handle| async move {
                info!(log, "Fetching mods");

                let Ok(_lock) = mod_index.refresh_lock.try_lock() else {
                    // just wait for the current refetch to complete.
                    _ = mod_index.refresh_lock.lock().await;
                    return Ok((None, ()));
                };

                #[cfg(feature = "statistics")]
                packed_semver::reset_version_repr_stats();

                mod_index.progress.reset();

                let progress_updater = async {
                    if let Some(app) = app {
                        loop {
                            handle.send_progress(app, &mod_index.progress);

                            mod_index.progress.updates().notified().await;
                        }
                    } else {
                        std::future::pending().await
                    }
                };

                let new_mod_index = async {
                    let mut chunk_urls = Vec::new();
                    GzipDecoder::new(
                        reqwest
                            .get(&*game.thunderstore_url)
                            .send()
                            .await
                            .context("Failed to fetch chunk URLs from Thunderstore")?
                            .error_for_status()
                            .context("Failed to fetch chunk URLs from Thunderstore")?
                            .reader_with_progress(&mod_index.progress),
                    )
                    .read_to_end(&mut chunk_urls)
                    .await
                    .context("Failed to fetch chunk URLs from Thunderstore")?;
                    let chunk_urls =
                        tokio::task::block_in_place(|| simd_json::from_slice::<Vec<Url>>(&mut chunk_urls))
                            .context("Unable to decode chunk URLs from Thunderstore")?;

                    let started_at = std::time::Instant::now();

                    // Each chunk's JSON takes several times its encoded size while it's decoded, so
                    // bound how many are in flight to bound the peak memory use.
                    futures_util::stream::iter(chunk_urls.into_iter().map(|url| async {
                        let log = log.clone();
                        let reqwest = reqwest.clone();
                        tokio::task::spawn(async move {
                            let spawned_at = std::time::Instant::now();
                            let latency = spawned_at.duration_since(started_at);
                            let mut buf = Vec::new();
                            {
                                let mut rdr = GzipDecoder::new(
                                    reqwest
                                        .get(url.clone())
                                        .send()
                                        .await
                                        .context("Failed to fetch chunk from Thunderstore")?
                                        .error_for_status()
                                        .context("Failed to fetch chunk from Thunderstore")?
                                        .reader_with_progress(&mod_index.progress),
                                );
                                rdr.read_to_end(&mut buf).await?;
                            }
                            let fetched_at = std::time::Instant::now();
                            let fetched_in = fetched_at.duration_since(spawned_at);
                            let index = tokio::task::block_in_place(move || {
                                let buf_len = buf.len();
                                // TODO: rkyv serialize from simd_json tape directly, validating as we go
                                let mods = simd_json::from_slice::<Vec<ModRef>>(&mut buf)?;
                                let decoded_at = std::time::Instant::now();
                                let decoded_in = decoded_at.duration_since(fetched_at);

                                #[cfg(feature = "statistics")]
                                #[derive(Default)]
                                struct Statistics {
                                    values: usize,
                                    total_bytes: usize,
                                    average_uses: f64,
                                    single_use_entries: usize,
                                }
                                #[cfg(not(feature = "statistics"))]
                                struct Statistics;
                                impl std::fmt::Display for Statistics {
                                    fn fmt(&self, _f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                                        #[cfg(feature = "statistics")]
                                        {
                                            let Statistics { values, total_bytes, average_uses, single_use_entries } = self;
                                            write!(_f, "{values} strings interned, {total_bytes} bytes, avg. {average_uses} uses/string, {single_use_entries} single-use strings")?;
                                        }
                                        Ok(())
                                    }
                                }

                                let (buf, stats) = rkyv::util::with_arena(|arena| {
                                    let mut serializer = rkyv_intern::InterningAdapter::new(
                                        rkyv_intern::InterningAdapter::new(
                                            rkyv::ser::Serializer::new(
                                                rkyv::util::AlignedVec::<16>::with_capacity(buf_len / 4),
                                                arena.acquire(),
                                                rkyv::ser::sharing::Share::new(),
                                            ),
                                            Interner::<ModId<'_>>::default(),
                                        ),
                                        Interner::<String>::default(),
                                    );
                                    rkyv::api::serialize_using::<_, rkyv::rancor::Error>(
                                        &mods,
                                        &mut serializer,
                                    )?;
                                    let (serializer, _interner) = serializer.into_components();
                                    #[cfg(feature = "statistics")]
                                    #[derive(Default)]
                                    struct StatisticsAccumulator {
                                        total_bytes: usize,
                                        total_uses: usize,
                                        single_use_entries: usize,
                                    }
                                    #[cfg(feature = "statistics")]
                                    let stats = _interner.iter().map(|(s, e)| (s.len(), e.ref_cnt.get())).fold(StatisticsAccumulator::default(), |mut stats, (len, ref_cnt)| {
                                        stats.total_bytes += len;
                                        stats.total_uses += ref_cnt;
                                        if ref_cnt == 1 {
                                            stats.single_use_entries += 1;
                                        }
                                        stats
                                    });
                                    Ok::<_, rkyv::rancor::Error>((serializer.into_serializer().into_writer(), {
                                        #[cfg(feature = "statistics")]
                                        {
                                            Statistics {
                                                values: _interner.len(),
                                                total_bytes: stats.total_bytes,
                                                average_uses: stats.total_uses as f64 / _interner.len() as f64,
                                                single_use_entries: stats.single_use_entries,
                                            }
                                        }
                                        #[cfg(not(feature = "statistics"))]
                                        {
                                            Statistics
                                        }
                                    }))
                                })?;
                                let encoded_at = std::time::Instant::now();
                                let encoded_in = encoded_at.duration_since(decoded_at);
                                let stats_prefix = if cfg!(feature = "statistics") { ", " } else { "" };
                                info!(
                                    log,
                                    "{buf_len} bytes of JSON -> {} bytes in memory ({:.2}%{stats_prefix}{stats}), {latency:?} spawning, {fetched_in:?} fetching, {decoded_in:?} decoding, {encoded_in:?} encoding",
                                    buf.len(),
                                    (buf.len() as f64 / buf_len as f64) * 100.0
                                );
                                let index = MemoryModIndexChunk::new(buf, |data| {
                                    if cfg!(debug_assertions) {
                                        rkyv::access::<_, rkyv::rancor::Error>(data)
                                    } else{
                                        // SAFETY: rkyv just gave us this data. We trust it.
                                        Ok(unsafe { rkyv::access_unchecked(data) })
                                    }
                                }).with_context(|| format!("Failed to create mod index from chunk at {url:?}"))?;
                                Ok::<_, anyhow::Error>(index)
                            });
                            // decoding freed several times the chunk's size on this thread
                            crate::util::release_freed_memory();
                            index
                        })
                        .await?
                    }))
                    .buffered(MAX_CHUNKS_IN_FLIGHT)
                    .try_collect::<Vec<_>>()
                    .await
                };
                let new_mod_index = select! {
                    // The "fair" strategy employed by select! should be entirely unnecessary for
                    // this particular use case. `progress_updater` never polls Ready, so it cannot
                    // starve new_mod_index.
                    biased;
                    _ = progress_updater => unreachable!(),
                    r = new_mod_index => r?,
                };
                *mod_index.data.write().await = MemoryModIndex::new(new_mod_index);
                // the index replaced, if any
                crate::util::release_freed_memory();

                #[cfg(feature = "statistics")]
                let (inline_version_count, out_of_line_version_count) = packed_semver::get_version_repr_stats();
                #[cfg(not(feature = "statistics"))]
                let (inline_version_count, out_of_line_version_count) = (None::<u32>, None::<u32>);
                info!(log, "Finished fetching mods"; "inline_version_count" => inline_version_count, "out_of_line_version_count" => out_of_line_version_count);

                Ok::<_, anyhow::Error>((None, ()))
            })
            .await
            .map_err(Into::into)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SortColumn {
    Relevance,
    Name,
    Owner,
    Downloads,
    Size,
}

impl SortColumn {
    pub const VALUES: &[Self] = &[
        Self::Relevance,
        Self::Name,
        Self::Owner,
        Self::Downloads,
        Self::Size,
    ];

    pub const VALUE_COUNT: usize = Self::VALUES.len();
}

pub type ModIndexReadGuard = RwLockReadGuard<'static, MemoryModIndex>;

/// Reads a game's mod index once it's been fetched, which it may not have been yet when the app
/// has just started, and which `read_mod_index` doesn't wait for.
pub async fn read_fetched_mod_index(app: &AppHandle, game: &str) -> Result<ModIndexReadGuard> {
    fetch_mod_index(Some(app), &app.state(), game, false, None).await?;
    read_mod_index(game).await
}

pub async fn read_mod_index(game: &str) -> Result<ModIndexReadGuard> {
    let game = *games_by_id()?.get(game).context("No such game")?;
    Ok(MOD_INDEXES
        .get(&*game.thunderstore_url)
        .unwrap()
        .data
        .read()
        .await)
}

/// Counts the mods that match a query. `query_mod_index` counts them as well, for the app.
#[cfg(test)]
pub fn count_mod_index<'a>(mod_index: &'a ModIndexReadGuard, query: &str) -> Result<usize> {
    let log = slog_scope::logger();

    trace!(log, "Counting mods in mod index");

    let start = Instant::now();

    let count = mod_index
        .mods()
        .filter_map(|(_, m)| score_mod(&log, query, m))
        .filter(|&(_, score)| search::should_include(score))
        .count();

    let elapsed_counting = Instant::now() - start;

    debug!(log, "Counted mods in mod index ({:?})", elapsed_counting);

    Ok(count)
}

/// The mods that match a query, in order, by their positions in the mod index.
pub type QueryResults = Arc<[(ModPosition, Score)]>;

/// `sort` must not include the same [`SortColumn`] more than once.
///
/// The results of the last query are kept, as its pages are asked for one at a time, which would
/// otherwise search and sort the whole index again for each. They are only reused for the same
/// index, query, and sort, which must be all that they depend on.
pub fn query_mod_index(
    mod_index: &ModIndexReadGuard,
    query: &str,
    sort: &[SortOption<SortColumn>],
) -> Result<QueryResults> {
    struct LastQuery {
        index_id: u64,
        query: String,
        sort: Vec<SortOption<SortColumn>>,
        results: QueryResults,
    }
    static LAST_QUERY: parking_lot::Mutex<Option<LastQuery>> = parking_lot::const_mutex(None);

    if let Some(last) = &*LAST_QUERY.lock() {
        if last.index_id == mod_index.id() && last.query == query && last.sort == sort {
            return Ok(last.results.clone());
        }
    }
    let results = search_mod_index(mod_index, query, sort);
    *LAST_QUERY.lock() = Some(LastQuery {
        index_id: mod_index.id(),
        query: query.to_owned(),
        sort: sort.to_vec(),
        results: results.clone(),
    });
    Ok(results)
}

fn search_mod_index(
    mod_index: &MemoryModIndex,
    query: &str,
    sort: &[SortOption<SortColumn>],
) -> QueryResults {
    let log = slog_scope::logger();

    trace!(log, "Querying mod index");

    let start = Instant::now();

    // the total downloads of each mod, summed once rather than in every comparison
    let sum_downloads = sort
        .iter()
        .any(|o| matches!(o.column, SortColumn::Downloads));
    let mut buf = Vec::new();

    for (position, m) in mod_index.mods() {
        let Some((m, score)) = score_mod(&log, query, m) else {
            continue;
        };
        if !search::should_include(score) {
            continue;
        }
        let downloads = if sum_downloads {
            m.versions.iter().map(|v| u64::from(v.downloads)).sum()
        } else {
            0
        };
        buf.push((position, m, score, downloads));
    }

    let now = Instant::now();
    let elapsed_collecting = now - start;
    let start = now;

    if !sort.is_empty() {
        buf.sort_unstable_by(|(_, m1, score1, downloads1), (_, m2, score2, downloads2)| {
            let mut ordering = std::cmp::Ordering::Equal;
            for &SortOption { column, descending } in sort {
                ordering = match column {
                    SortColumn::Relevance => score1.cmp(score2),
                    SortColumn::Name => m1.name.cmp(&m2.name),
                    SortColumn::Owner => m1.owner.cmp(&m2.owner),
                    SortColumn::Downloads => downloads1.cmp(downloads2),
                    SortColumn::Size => {
                        let latest_size =
                            |m: &ArchivedModRef| m.versions.first().map(|v| v.file_size);
                        latest_size(m1).cmp(&latest_size(m2))
                    }
                };
                if descending {
                    ordering = ordering.reverse();
                }
                if ordering.is_ne() {
                    break;
                }
            }
            ordering
        });
    }

    let elapsed_sorting = Instant::now() - start;

    debug!(
        log,
        "Queried mod index ({:?} collecting, {:?} sorting)", elapsed_collecting, elapsed_sorting
    );

    buf.into_iter()
        .map(|(position, _, score, _)| (position, score))
        .collect()
}

fn score_mod<'a, 'b>(
    _log: &slog::Logger,
    query: &str,
    m: &'a ArchivedModRef<'b>,
) -> Option<(&'a ArchivedModRef<'b>, Score)> {
    if query.is_empty() {
        Some((m, Score::MAX))
    } else {
        let owner_score =
            search::score(&query, &m.owner).map(|s| std::cmp::max(s / 128, Score::ZERO));
        let name_score = search::score(&query, &m.name);
        let score = search::add_scores(name_score, owner_score)?;
        let boosted_score = score
            * m.versions
                .iter()
                .map(|v| v.downloads.to_native())
                .sum::<u64>()
                .checked_ilog10()
                .unwrap_or(1)
                .max(1);
        Some((m, boosted_score))
    }
}

pub async fn get_from_mod_index<'a>(
    mod_index: &'a ModIndexReadGuard,
    mod_ids: &[ModId<'_>],
) -> Result<Vec<Option<&'a ArchivedModRef<'a>>>> {
    Ok(mod_ids.iter().map(|&id| mod_index.find(id)).collect())
}

pub async fn get_one_from_mod_index<'a>(
    mod_index: &'a ModIndexReadGuard,
    mod_id: ModId<'_>,
) -> Result<Option<&'a ArchivedModRef<'a>>> {
    Ok(mod_index.find(mod_id))
}

#[cfg(test)]
mod tests {
    use manderrow_types::mods::{ArchivedModRef, ModId};

    use crate::{
        mod_index::ModIndexReadGuard,
        util::search::{Score, SortOption},
        Reqwest,
    };

    #[test]
    fn mod_index_fetching() {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("unable to build tokio runtime")
            .block_on(async {
                let reqwest = Reqwest(reqwest::Client::new());
                super::fetch_mod_index(None, &reqwest, "lethal-company", true, None)
                    .await
                    .unwrap();

                let mod_index = super::read_mod_index("lethal-company").await.unwrap();

                let mod_count = super::count_mod_index(&mod_index, "").unwrap();
                assert!(
                    mod_count >= 40_000,
                    "mod count is lower than expected: {}",
                    mod_count
                );

                let mods = super::query_mod_index(&mod_index, "", &[]).unwrap();
                assert_eq!(mods.len(), mod_count);
            });
    }

    #[test]
    fn planning_the_most_downloaded_mods() {
        use manderrow_resolver::{Choices, Request};
        use manderrow_types::mods::ModIdBuf;

        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("unable to build tokio runtime")
            .block_on(async {
                let reqwest = Reqwest(reqwest::Client::new());
                super::fetch_mod_index(None, &reqwest, "lethal-company", true, None)
                    .await
                    .unwrap();

                let mod_index = super::read_mod_index("lethal-company").await.unwrap();
                let by_downloads = super::query_mod_index(
                    &mod_index,
                    "",
                    &[SortOption {
                        column: super::SortColumn::Downloads,
                        descending: true,
                    }],
                )
                .unwrap();
                let requests = by_downloads
                    .iter()
                    .map(|&(position, _)| mod_index.get(position))
                    .filter(|m| {
                        !m.is_deprecated && !m.categories.iter().any(|c| &**c == "Modpacks")
                    })
                    .map(|m| ModIdBuf::new(&m.owner, &m.name))
                    .filter(|id| id.as_id() != super::BEP_IN_EX_PACK)
                    .take(200)
                    .map(|id| Request::Install { id, version: None })
                    .collect::<Vec<_>>();

                let start = std::time::Instant::now();
                let plan = manderrow_resolver::plan(&*mod_index, &[], &requests, &Choices::new());
                let elapsed = start.elapsed();
                let broken = plan
                    .problems
                    .iter()
                    .filter(|p| p.problem.severity() == manderrow_resolver::Severity::Warning)
                    .map(|p| &p.problem.id)
                    .collect::<std::collections::BTreeSet<_>>();
                eprintln!(
                    "planned {} changes, with {} mods that may not work, in {elapsed:?}",
                    plan.changes.len(),
                    broken.len(),
                );
                assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
                assert!(plan.changes.len() >= requests.len());
                let again = manderrow_resolver::plan(&*mod_index, &[], &requests, &Choices::new());
                assert_eq!(plan, again, "a plan is the same every time");
            });
    }

    #[test]
    fn mod_index_finding() {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("unable to build tokio runtime")
            .block_on(async {
                let reqwest = Reqwest(reqwest::Client::new());
                super::fetch_mod_index(None, &reqwest, "lethal-company", true, None)
                    .await
                    .unwrap();

                let mod_index = super::read_mod_index("lethal-company").await.unwrap();

                for (_, m) in mod_index.mods() {
                    let id = ModId {
                        owner: (&*m.owner).into(),
                        name: (&*m.name).into(),
                    };
                    let found = mod_index
                        .find(id)
                        .unwrap_or_else(|| panic!("{id} not found"));
                    assert_eq!((&*found.owner, &*found.name), (&*m.owner, &*m.name));
                }
                let missing = ModId {
                    owner: "Nobody".into(),
                    name: "Nothing".into(),
                };
                assert!(mod_index.find(missing).is_none());
            });
    }

    #[test]
    fn mod_index_querying_relevance() {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("unable to build tokio runtime")
            .block_on(async {
                let reqwest = Reqwest(reqwest::Client::new());
                super::fetch_mod_index(None, &reqwest, "lethal-company", true, None)
                    .await
                    .unwrap();

                let mod_index = super::read_mod_index("lethal-company").await.unwrap();

                assert_top_result(
                    &mod_index,
                    "more",
                    &[
                        // it would be ideal if these were swapped
                        ("2wheelsNcoffee", "moresuits_2WC"),
                        ("notnotnotswipez", "MoreCompany"),
                    ],
                )
                .await;
                assert_top_result(
                    &mod_index,
                    "com",
                    &[
                        ("HHunter", "company_cruiser_steering_fix"),
                        // this should certainly not be ranked this high
                        ("Xaymar", "common"),
                        ("notnotnotswipez", "MoreCompany"),
                    ],
                )
                .await;
            });
    }

    async fn assert_top_result(
        mod_index: &ModIndexReadGuard,
        query: &str,
        top_expected: &[(&str, &str)],
    ) {
        let mod_count = super::count_mod_index(&mod_index, query).unwrap();
        assert!(
            mod_count >= top_expected.len(),
            "mod count is lower than expected: {}",
            mod_count
        );

        let mods = super::query_mod_index(
            &mod_index,
            query,
            &[SortOption {
                column: super::SortColumn::Relevance,
                descending: true,
            }],
        )
        .unwrap()
        .iter()
        .map(|&(position, score)| (mod_index.get(position), score))
        .collect::<Vec<_>>();
        assert_eq!(mods.len(), mod_count);
        for ((m, _), &id) in mods.iter().zip(top_expected) {
            assert_eq!((&*m.owner, &*m.name), id, "{}", TopResults(&mods));
        }
    }

    struct TopResults<'a, 'b, 'c>(&'a [(&'b ArchivedModRef<'c>, Score)]);

    impl std::fmt::Display for TopResults<'_, '_, '_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            // this is gross, but we're in a test. Who cares.
            let score_width = self.0[0].1.to_string().len();
            write!(
                f,
                "the top results are: {:#?}",
                self.0
                    .iter()
                    .map(|(m, s)| std::fmt::from_fn(move |f| {
                        write!(
                            f,
                            "{: >score_width$}: {}-{}",
                            s,
                            &*m.owner,
                            &*m.name,
                            score_width = score_width
                        )
                    }))
                    .take(20)
                    .collect::<Vec<_>>()
            )
        }
    }
}
