//! Importing modpacks as profiles.

pub mod thunderstore;

use anyhow::{anyhow, bail, Context};
use futures_util::stream::FuturesUnordered;
use futures_util::TryStreamExt;
use manderrow_resolver::{Index as _, Request};
use manderrow_types::mods::{ModId, ModIdBuf};
use packed_semver::Version;
use tokio_util::compat::FuturesAsyncReadCompatExt;
use uuid::Uuid;

use crate::app::AppHandle;
use crate::mod_index::{fetch_mod_index, read_mod_index};
use crate::profiles::{self, profile_path, ChangeSet, Confirmation};
use crate::tasks::{TaskBuilder, TaskError, TaskHandle};
use crate::{tasks, CommandError, Reqwest};

/// What a modpack would make of a profile.
#[derive(Debug)]
pub struct Modpack {
    pub name: String,
    pub mods: Vec<ModpackMod>,
    /// The paths of the files it adds to the profile, as its mods' configuration.
    pub files: Vec<String>,
}

/// A version of a mod in a modpack.
#[derive(Debug)]
pub struct ModpackMod {
    pub owner: String,
    pub name: String,
    pub version: String,
    /// Whether the game's mod index lists the version, which it must for the modpack to be
    /// imported.
    pub listed: bool,
}

/// Looks up a modpack that's been shared as a Thunderstore profile code, to import into a game's
/// profiles. `task_id` is the lookup's task.
pub async fn preview_thunderstore_modpack(
    app: &AppHandle,
    reqwest: &Reqwest,
    thunderstore_id: Uuid,
    game: &str,
    task_id: tasks::Id,
) -> Result<Modpack, CommandError> {
    let log = slog_scope::logger();

    let mut profile =
        thunderstore::lookup_profile(Some(app), &log, reqwest, thunderstore_id, Some(task_id))
            .await?;

    fetch_mod_index(Some(app), reqwest, game, false, None).await?;
    let index = read_mod_index(game).await?;
    let mods = profile
        .manifest
        .mods
        .iter()
        .map(|m| {
            let (owner, name) = m.full_name.components();
            let listed = Version::try_from(m.version).is_ok_and(|version| {
                let id = ModId {
                    owner: owner.into(),
                    name: name.into(),
                };
                index.version(id, version).is_some()
            });
            ModpackMod {
                owner: owner.to_owned(),
                name: name.to_owned(),
                version: m.version.to_string(),
                listed,
            }
        })
        .collect();
    drop(index);

    let mut files = Vec::with_capacity(profile.archive.len());

    for i in 0..profile.archive.len() {
        let file = profile
            .archive
            .by_index(i)
            .context("Failed to open file in archive")?;

        // as importing skips them
        if file.is_dir() {
            continue;
        }

        let Some(path) = thunderstore::get_archive_file_path(&file)? else {
            continue;
        };

        let path = path
            .into_os_string()
            .into_string()
            .map_err(|s| anyhow!("Path must be valid Unicode: {s:?}"))?;

        files.push(path);
    }

    Ok(Modpack {
        name: profile.manifest.profile_name,
        mods,
        files,
    })
}

/// Tells of the task of a mod's installation, by the mod's owner and name, as it starts.
pub type OnModTask = dyn Fn(&str, &str, tasks::Id) + Sync;

/// Imports a modpack that's been shared as a Thunderstore profile code as a new profile, and
/// returns its id. Importing onto an existing profile isn't supported yet.
pub async fn import_thunderstore_modpack(
    app: &AppHandle,
    reqwest: &Reqwest,
    thunderstore_id: Uuid,
    game: &str,
    profile_id: Option<Uuid>,
    on_mod_task: &OnModTask,
    task_id: tasks::Id,
) -> Result<Uuid, CommandError> {
    if profile_id.is_some() {
        return Err(anyhow!("Importing over existing profiles is not yet supported").into());
    }

    let log = slog_scope::logger();

    TaskBuilder::with_id(
        task_id,
        format!("Import modpack thunderstore:{thunderstore_id}"),
    )
    .kind(tasks::Kind::Aggregate)
    .progress_unit(tasks::ProgressUnit::Bytes)
    .run_with_handle(Some(app), |handle| async move {
        fetch_mod_index(
            Some(app),
            &app.state(),
            game,
            false,
            Some(handle.allocate_dependency(app)),
        )
        .await?;

        let profile = thunderstore::lookup_profile(
            Some(app),
            &log,
            reqwest,
            thunderstore_id,
            Some(handle.allocate_dependency(app)),
        )
        .await?;

        let (profile_id, is_new_profile) = match profile_id {
            Some(profile_id) => (profile_id, false),
            None => (
                crate::profiles::create_profile(
                    game.into(),
                    profile.manifest.profile_name.as_str().into(),
                )
                .await?,
                true,
            ),
        };

        if let Err(e) = import_onto_profile(app, profile, profile_id, on_mod_task, handle).await {
            if is_new_profile {
                crate::profiles::delete_profile(profile_id).await?;
            }
            return Err(e);
        }

        Ok((None, profile_id))
    })
    .await
    .map_err(|e: TaskError<anyhow::Error>| anyhow::Error::from(e).into())
}

async fn import_onto_profile(
    app: &AppHandle,
    profile: thunderstore::Profile,
    profile_id: Uuid,
    on_mod_task: &OnModTask,
    handle: TaskHandle,
) -> Result<(), anyhow::Error> {
    // every version the modpack lists is installed as it is, the user's own
    let mut requests = Vec::with_capacity(profile.manifest.mods.len());
    for m in &profile.manifest.mods {
        let id = ModIdBuf::new(m.full_name.namespace(), m.full_name.name());
        let version = Version::try_from(m.version).context("Invalid version")?;
        requests.push(Request::Install {
            id: id.clone(),
            version: Some(version),
        });
        if !m.enabled {
            requests.push(Request::Disable { id });
        }
    }
    let changes = ChangeSet {
        requests,
        ..ChangeSet::default()
    };
    let plan = profiles::plan_changes(app, profile_id, &changes).await?;
    if !plan.skipped.is_empty() {
        let skipped = plan
            .skipped
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        bail!("The modpack can't be imported: {}", skipped.join(", "));
    }
    let on_download = |id: &ModIdBuf, task| on_mod_task(&id.owner, &id.name, task);
    let task = handle.allocate_dependency(app);
    profiles::apply_changes(
        app,
        profile_id,
        &changes,
        Confirmation::Unasked,
        task,
        &on_download,
    )
    .await?;

    let profile_path = profile_path(profile_id);

    let rt = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let local_set = tokio::task::LocalSet::new();
        rt.block_on(local_set.run_until(async move {
            (0..profile.archive.len())
                .map(|i| {
                    let mut archive = profile.archive.clone();
                    let mut target_path = profile_path.clone();
                    async move {
                        tokio::task::spawn_local(async move {
                            let file = archive
                                .by_index(i)
                                .context("Failed to open file in archive")?;

                            if file.is_dir() {
                                return Ok(());
                            }

                            if file.is_symlink() {
                                bail!("Symlinks are not supported");
                            }

                            let Some(path) = thunderstore::get_archive_file_path(&file)? else {
                                return Ok(());
                            };

                            target_path.push(path);

                            tokio::fs::create_dir_all(target_path.parent().unwrap())
                                .await
                                .context("Unable to create target file parents")?;
                            let mut target_file = tokio::fs::File::create(&target_path)
                                .await
                                .with_context(|| {
                                    format!("Unable to create target file {:?}", target_path)
                                })?;

                            tokio::io::copy(
                                &mut futures_util::io::AllowStdIo::new(file).compat(),
                                &mut target_file,
                            )
                            .await
                            .context("Unable to write target file")?;

                            Ok::<_, anyhow::Error>(())
                        })
                        .await
                        .map_err(anyhow::Error::from)
                        .and_then(|r| r)
                    }
                })
                .collect::<FuturesUnordered<_>>()
                .try_collect::<()>()
                .await?;

            Ok(())
        }))
    })
    .await?
}
