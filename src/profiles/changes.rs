//! Changes to the mods installed in a profile: planned, so that the user can see what they'd do
//! before they're made, then made all at once, or not at all.
//!
//! What a change installs is staged first: each package is downloaded, or read from its file,
//! and extracted into the change's staging folder, with the changes the user made to the version
//! it replaces carried over, and the mod's manifest written. Then the mods' folders are renamed
//! into place by a [`transaction`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, ensure, Context as _, Result};
use futures_util::{StreamExt as _, TryStreamExt as _};
use manderrow_resolver::{Cause, Change, Choice, Choices, Plan, Request, Source};
use manderrow_types::mods::ModIdBuf;
use packed_semver::Version;
use slog::debug;
use tempfile::TempDir;
use uuid::Uuid;
use walkdir::WalkDir;

use super::layout;
use super::local::LocalPackage;
use super::mods::{read_profile_mods, ModManifest, ProfileMod, MANIFEST_FILE_NAME};
use super::transaction::{self, Journal, Rename, STAGING_FOLDER};
use super::{
    lock_profile, profile_path, read_profile, recover, CONFIG_FOLDER, DISABLED_FOLDER, MODS_FOLDER,
    PATCHERS_FOLDER,
};
use crate::app::AppHandle;
use crate::installing::{
    download_zip, extract_zip_file, merge_absent, stage_package, CacheOptions,
};
use crate::mod_index::{self, MemoryModIndex, BEP_IN_EX_PACK};
use crate::tasks::{self, DropStatus, TaskBuilder, TaskHandle};
use crate::Reqwest;

/// How many packages are downloaded at once.
const MAX_DOWNLOADS: usize = 4;

/// What the user asks of a profile's mods.
#[derive(Debug, Clone, Default)]
pub struct ChangeSet {
    pub requests: Vec<Request>,
    /// The mods to install from files, which are requested after `requests`.
    pub local: Vec<LocalPackage>,
    /// What the user chose for the mods that a plan without these choices reported.
    pub choices: Choices,
}

impl ChangeSet {
    /// Checks that the changes are ones that can be made.
    fn validate(&self) -> Result<()> {
        let installs_bep_in_ex = self.requests.iter().any(|request| {
            matches!(request, Request::Install { id, .. } if id.as_id() == BEP_IN_EX_PACK)
        });
        ensure!(
            !installs_bep_in_ex,
            "BepInEx pack is managed by manderrow and will be installed automatically if required"
        );
        Ok(())
    }

    fn requests(&self) -> Vec<Request> {
        let local = self.local.iter().map(LocalPackage::request);
        self.requests.iter().cloned().chain(local).collect()
    }

    fn local(&self, id: &ModIdBuf) -> Option<&LocalPackage> {
        self.local.iter().rev().find(|package| package.id() == *id)
    }
}

/// How the changes to apply were confirmed.
#[derive(Debug, Clone, Copy)]
pub enum Confirmation<'a> {
    /// The user confirmed this plan of them, which is applied only if they're still planned so.
    Confirmed(&'a Plan),
    /// The user wasn't asked: the changes are applied as planned, but for removing the mods that
    /// nothing would depend on, which are kept.
    Unasked,
}

#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    /// The changes are no longer planned as they were confirmed, as when the profile's mods or
    /// the mod index have changed since. This is the plan of them now.
    #[error("The changes would now be different from those confirmed")]
    Changed(Box<Plan>),
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

/// Tells of the task of the download of a mod's package as it starts.
pub type OnDownload<'a> = dyn Fn(&ModIdBuf, tasks::Id) + Sync + 'a;

/// Plans changes to a profile's mods, with the game's mod index, which is fetched first if it
/// hasn't been yet.
pub async fn plan_changes(app: &AppHandle, id: Uuid, changes: &ChangeSet) -> Result<Plan> {
    changes.validate()?;
    let installed = super::get_profile_mods(id).await?;
    let game = read_profile(id).await?.game;
    let index = mod_index::read_fetched_mod_index(app, &game).await?;
    Ok(plan_for(&index, &installed, changes, &changes.choices))
}

fn plan_for(
    index: &MemoryModIndex,
    installed: &[ProfileMod],
    changes: &ChangeSet,
    choices: &Choices,
) -> Plan {
    let installed = installed
        .iter()
        .map(ProfileMod::to_installed)
        .collect::<Vec<_>>();
    manderrow_resolver::plan(index, &installed, &changes.requests(), choices)
}

/// Applies changes to a profile's mods as they're planned now, all at once, or not at all, and
/// returns the plan applied. `task_id` is the task of applying them, which waits on the task of
/// each package's download, the first of which is for a mod that's requested, if one is.
pub async fn apply_changes(
    app: &AppHandle,
    id: Uuid,
    changes: &ChangeSet,
    confirmation: Confirmation<'_>,
    task_id: tasks::Id,
    on_download: &OnDownload<'_>,
) -> Result<Plan, ApplyError> {
    changes.validate()?;
    let log = slog_scope::logger();
    let lock = lock_profile(id).await;
    let profile = profile_path(id);
    recover(&log, &profile).await?;

    let installed = read_profile_mods(&profile).await?;
    let game = read_profile(id)
        .await
        .context("Unable to read the profile")?
        .game;
    let index = mod_index::read_fetched_mod_index(app, &game).await?;
    let mut plan = plan_for(&index, &installed, changes, &changes.choices);
    match confirmation {
        Confirmation::Confirmed(confirmed) => {
            if !plan.decides_as(confirmed) {
                return Err(ApplyError::Changed(Box::new(plan)));
            }
        }
        Confirmation::Unasked => {
            let unused = plan
                .changes
                .iter()
                .filter(|change| change.cause == Cause::Unused)
                .map(|change| (change.id.clone(), Choice::Keep))
                .collect::<Vec<_>>();
            if !unused.is_empty() {
                let mut choices = changes.choices.clone();
                choices.extend(unused);
                plan = plan_for(&index, &installed, changes, &choices);
            }
        }
    }
    if plan.changes.is_empty() {
        return Ok(plan);
    }

    let manifests = installed
        .into_iter()
        .map(|m| (m.id(), m.manifest))
        .collect::<BTreeMap<_, _>>();
    let staged = plan
        .changes
        .iter()
        .map(|change| Staged::of(&index, changes, &manifests, change))
        .collect::<Result<Vec<_>>>()?;
    // the downloads can be long, and the index can't be fetched again while it's read
    drop(index);

    let handle = TaskBuilder::with_id(task_id, title(&plan))
        .kind(tasks::Kind::Aggregate)
        .progress_unit(tasks::ProgressUnit::Bytes)
        .create(app)
        .await
        .map_err(anyhow::Error::from)?;
    let (handle, (staging, journal)) = tasks::run_non_terminal(Some(handle), |task| {
        stage(&log, app, task, &profile, &plan, &staged, on_download)
    })
    .await
    .map_err(anyhow::Error::from)?;
    let handle = handle.expect("the task was created");

    // Once the renames begin, they're made, or undone, even if this is cancelled. The lock is
    // kept until then.
    let made = tokio::task::spawn_blocking(move || {
        let _lock = lock;
        let staging = staging.keep();
        transaction::run(&log, &profile, &staging, &journal)
    })
    .await
    .map_err(anyhow::Error::from)
    .and_then(|made| made.map_err(anyhow::Error::from));
    match made {
        Ok(()) => {
            handle.drop(DropStatus::Success { success: None });
            Ok(plan)
        }
        Err(e) => {
            handle.fail(&format_args!("{e:#}"));
            Err(e.into())
        }
    }
}

/// Stages a change to a profile in a new folder of its staging folder, and plans the renames that
/// make it.
async fn stage(
    log: &slog::Logger,
    app: &AppHandle,
    task: TaskHandle,
    profile: &Path,
    plan: &Plan,
    staged: &[Staged],
    on_download: &OnDownload<'_>,
) -> Result<(TempDir, Journal)> {
    let staging_root = profile.join(STAGING_FOLDER);
    tokio::fs::create_dir_all(&staging_root)
        .await
        .with_context(|| format!("Failed to create {staging_root:?}"))?;
    let staging = tempfile::Builder::new()
        .prefix("change-")
        .tempdir_in(&staging_root)
        .context("Failed to create a staging folder")?;
    let reqwest = app.state::<Reqwest>();
    let context = StageContext {
        log,
        app,
        reqwest: &reqwest,
        task,
        profile,
        staging: staging.path(),
        on_download,
    };
    context.stage_all(plan, staged).await?;
    let journal = renames(profile, staging.path(), plan, staged)?;
    Ok((staging, journal))
}

/// The task's title: what's requested, if it's one thing.
fn title(plan: &Plan) -> String {
    let mut requested = plan
        .changes
        .iter()
        .filter(|change| change.cause == Cause::Requested);
    match (requested.next(), requested.next()) {
        (Some(change), None) => match (change.from, change.to) {
            (_, None) => format!("Uninstall {}", change.id),
            (Some(from), Some(to)) if from.version == to.version && from.enabled != to.enabled => {
                let verb = if to.enabled { "Enable" } else { "Disable" };
                format!("{verb} {}", change.id)
            }
            (_, Some(to)) => format!("Install {}-{}", change.id, to.version),
        },
        _ => format!("Change {} mods", plan.changes.len()),
    }
}

/// What a change has to stage: a package to install, or a manifest to write.
enum Staged {
    Package {
        source: Package,
        manifest: ModManifest,
    },
    /// The manifest of a mod that's kept as it is, but for why it's installed.
    Manifest(ModManifest),
    Nothing,
}

/// Where a package comes from.
enum Package {
    Index { version: Version },
    Local { path: PathBuf },
}

impl Staged {
    fn of(
        index: &MemoryModIndex,
        changes: &ChangeSet,
        installed: &BTreeMap<ModIdBuf, ModManifest>,
        change: &Change,
    ) -> Result<Self> {
        let Some(to) = change.to else {
            return Ok(Self::Nothing);
        };
        match to.source {
            Source::Local => {
                // one that's installed already, and isn't requested from a file again, is kept
                if let Some(package) = changes.local(&change.id) {
                    let manifest = ModManifest {
                        reason: to.reason,
                        ..package.manifest.clone()
                    };
                    let source = Package::Local {
                        path: package.path.clone(),
                    };
                    return Ok(Self::Package { source, manifest });
                }
            }
            Source::Index => {
                let installed = change
                    .from
                    .is_some_and(|from| from.source == Source::Index && from.version == to.version);
                if !installed {
                    let m = index
                        .find(change.id.as_id())
                        .with_context(|| format!("{} isn't in the mod index", change.id))?;
                    let version = m
                        .versions
                        .iter()
                        .find(|v| v.version_number.get() == to.version)
                        .with_context(|| {
                            format!("{}-{} isn't in the mod index", change.id, to.version)
                        })?;
                    let manifest = ModManifest::from_index(m, version, to.reason);
                    let source = Package::Index {
                        version: to.version,
                    };
                    return Ok(Self::Package { source, manifest });
                }
            }
        }
        match (change.from, installed.get(&change.id)) {
            (Some(from), Some(manifest)) if from.reason != to.reason => {
                Ok(Self::Manifest(ModManifest {
                    reason: to.reason,
                    ..manifest.clone()
                }))
            }
            _ => Ok(Self::Nothing),
        }
    }
}

/// Where a mod's files are in a profile, relative to it.
#[derive(PartialEq, Eq)]
struct Location {
    mods: PathBuf,
    patchers: PathBuf,
}

impl Location {
    fn of(id: &ModIdBuf, enabled: bool) -> Self {
        let root = if enabled {
            PathBuf::new()
        } else {
            PathBuf::from(DISABLED_FOLDER)
        };
        let folder = id.to_string();
        Self {
            mods: root.join(MODS_FOLDER).join(&folder),
            patchers: root.join(PATCHERS_FOLDER).join(folder),
        }
    }
}

/// The folder of a change's `i`th change's staged files.
fn new_folder(staging: &Path, i: usize) -> PathBuf {
    staging.join("new").join(i.to_string())
}

/// The folder of what a change's `i`th change replaces.
fn old_folder(staging: &Path, i: usize) -> PathBuf {
    staging.join("old").join(i.to_string())
}

struct StageContext<'a> {
    log: &'a slog::Logger,
    app: &'a AppHandle,
    reqwest: &'a Reqwest,
    task: TaskHandle,
    profile: &'a Path,
    staging: &'a Path,
    on_download: &'a OnDownload<'a>,
}

impl StageContext<'_> {
    async fn stage_all(&self, plan: &Plan, staged: &[Staged]) -> Result<()> {
        // each download's task is allocated as the task's dependency in this order, so that its
        // first is for a mod that's requested, which is the one the UI shows
        let mut order = (0..plan.changes.len()).collect::<Vec<_>>();
        order.sort_by_key(|&i| plan.changes[i].cause != Cause::Requested);
        let downloads = order
            .into_iter()
            .map(|i| {
                let task = matches!(
                    staged[i],
                    Staged::Package {
                        source: Package::Index { .. },
                        ..
                    }
                )
                .then(|| self.task.allocate_dependency(self.app));
                (i, task)
            })
            .collect::<Vec<_>>();
        futures_util::stream::iter(downloads)
            .map(|(i, task)| self.stage(i, &plan.changes[i], &staged[i], task))
            .buffer_unordered(MAX_DOWNLOADS)
            .try_collect::<()>()
            .await
    }

    async fn stage(
        &self,
        i: usize,
        change: &Change,
        staged: &Staged,
        task: Option<tasks::Id>,
    ) -> Result<()> {
        let new = new_folder(self.staging, i);
        let (source, manifest) = match staged {
            Staged::Nothing => return Ok(()),
            Staged::Manifest(manifest) => {
                tokio::fs::create_dir_all(&new).await?;
                return write_manifest(&new, manifest).await;
            }
            Staged::Package { source, manifest } => (source, manifest),
        };
        let package = new.join("package");
        tokio::fs::create_dir_all(&package).await?;
        match (source, task) {
            (Package::Index { version }, Some(task)) => {
                (self.on_download)(&change.id, task);
                let url = format!(
                    "https://gcdn.thunderstore.io/live/repository/packages/{}-{version}.zip",
                    change.id
                );
                download_zip(
                    Some(self.app),
                    self.log,
                    self.reqwest,
                    format!("{}-{version}", change.id),
                    &url,
                    Some(CacheOptions::by_url()),
                    &package,
                    Some(task),
                )
                .await?;
            }
            (Package::Index { .. }, None) => unreachable!("a download has a task"),
            (Package::Local { path }, _) => {
                tokio::task::block_in_place(|| extract_zip_file(path, &package))
                    .with_context(|| format!("Unable to extract {path:?}"))?;
            }
        }
        tokio::task::block_in_place(|| layout::lay_out(self.log, &package, &new))?;
        tokio::fs::remove_dir_all(&package).await?;

        let mods = new.join(MODS_FOLDER);
        tokio::fs::create_dir_all(&mods).await?;
        let patchers = new.join(PATCHERS_FOLDER);
        let has_patchers = tokio::fs::try_exists(&patchers).await?;

        let from = change
            .from
            .map(|from| Location::of(&change.id, from.enabled));
        let to = Location::of(&change.id, change.to.map_or(true, |to| to.enabled));
        let existing = |path: &Path| {
            let path = self.profile.join(path);
            path.is_dir().then_some(path)
        };
        let installed = from.as_ref().and_then(|from| existing(&from.mods));
        stage_package(self.log, &mods, installed.as_deref()).await?;
        if has_patchers {
            let installed = from.as_ref().and_then(|from| existing(&from.patchers));
            stage_package(self.log, &patchers, installed.as_deref()).await?;
        }
        // what's left where it's going, as by the uninstaller of earlier versions of the app,
        // which left the files that the user changed, is kept in it
        if from.as_ref() != Some(&to) {
            if let Some(left) = existing(&to.mods) {
                merge_absent(self.log, &left, &mods).await?;
            }
            if let Some(left) = existing(&to.patchers).filter(|_| has_patchers) {
                merge_absent(self.log, &left, &patchers).await?;
            }
        }
        // written after the package is indexed, as it didn't come with it
        write_manifest(&mods, manifest).await?;
        debug!(self.log, "Staged {} in {new:?}", change.id);
        Ok(())
    }
}

async fn write_manifest(folder: &Path, manifest: &ModManifest) -> Result<()> {
    let path = folder.join(MANIFEST_FILE_NAME);
    let json = serde_json::to_vec(manifest)?;
    tokio::fs::write(&path, json)
        .await
        .with_context(|| format!("Failed to write {path:?}"))
}

/// The renames that make a change whose changes are staged in `staging`, with what they replace
/// moved into it.
fn renames(profile: &Path, staging: &Path, plan: &Plan, staged: &[Staged]) -> Result<Journal> {
    let staging = staging
        .strip_prefix(profile)
        .context("The staging folder must be in the profile")?;
    let mut renames = Renames {
        profile,
        journal: Journal::default(),
    };
    for (i, (change, staged)) in plan.changes.iter().zip(staged).enumerate() {
        let (new, old) = (new_folder(staging, i), old_folder(staging, i));
        let from = change
            .from
            .map(|from| Location::of(&change.id, from.enabled));
        let to = change.to.map(|to| Location::of(&change.id, to.enabled));
        if let Staged::Package { .. } = staged {
            if let Some(from) = &from {
                renames.vacate(&from.mods, old.join(MODS_FOLDER));
                renames.vacate(&from.patchers, old.join(PATCHERS_FOLDER));
            }
            let to = to
                .as_ref()
                .context("A package is staged for a mod to install")?;
            if from.as_ref() != Some(to) {
                renames.vacate(&to.mods, old.join("left-mods"));
                renames.vacate(&to.patchers, old.join("left-patchers"));
            }
            renames.push(new.join(MODS_FOLDER), to.mods.clone());
            renames.vacate(&new.join(PATCHERS_FOLDER), to.patchers.clone());
            renames.add_config(&new.join(CONFIG_FOLDER))?;
            continue;
        }
        match (from, to) {
            (Some(from), None) => {
                renames.vacate(&from.mods, old.join(MODS_FOLDER));
                renames.vacate(&from.patchers, old.join(PATCHERS_FOLDER));
            }
            (Some(from), Some(to)) => {
                if from != to {
                    renames.vacate(&to.mods, old.join("left-mods"));
                    renames.vacate(&to.patchers, old.join("left-patchers"));
                    renames.vacate(&from.mods, to.mods.clone());
                    renames.vacate(&from.patchers, to.patchers.clone());
                }
                if let Staged::Manifest(_) = staged {
                    let manifest = to.mods.join(MANIFEST_FILE_NAME);
                    renames.vacate(&manifest, old.join(MANIFEST_FILE_NAME));
                    renames.push(new.join(MANIFEST_FILE_NAME), manifest);
                }
            }
            (None, _) => return Err(anyhow!("{} is installed without a package", change.id)),
        }
    }
    Ok(renames.journal)
}

struct Renames<'a> {
    profile: &'a Path,
    journal: Journal,
}

impl Renames<'_> {
    fn push(&mut self, from: PathBuf, to: PathBuf) {
        self.journal.renames.push(Rename { from, to });
    }

    /// Renames what's at `path` to `to`, if anything will be there once the renames so far are
    /// made. That's decided now, with the profile locked, which it stays until they're made.
    fn vacate(&mut self, path: &Path, to: PathBuf) {
        if self.exists(path) {
            self.push(path.to_owned(), to);
        }
    }

    /// Adds the configuration files staged in `staged` to the profile's, but for those it has
    /// already, which the user may have changed. They're the profile's from then on, and are kept
    /// once the mod is removed.
    fn add_config(&mut self, staged: &Path) -> Result<()> {
        let root = self.profile.join(staged);
        if !root.is_dir() {
            return Ok(());
        }
        for entry in WalkDir::new(&root).sort_by_file_name() {
            let entry = entry?;
            if entry.file_type().is_dir() {
                continue;
            }
            let path = entry.path().strip_prefix(&root)?;
            let target = Path::new(CONFIG_FOLDER).join(path);
            if !self.exists(&target) {
                self.push(staged.join(path), target);
            }
        }
        Ok(())
    }

    /// Whether anything will be at `path` once the renames so far are made.
    fn exists(&self, path: &Path) -> bool {
        self.now_at(path)
            .is_some_and(|now| self.profile.join(now).symlink_metadata().is_ok())
    }

    /// Where what will be at `path` once the renames so far are made is now, or `None` if they
    /// rename it away.
    fn now_at(&self, path: &Path) -> Option<PathBuf> {
        let mut path = path.to_owned();
        for rename in self.journal.renames.iter().rev() {
            if let Ok(rest) = path.strip_prefix(&rename.to) {
                path = if rest.as_os_str().is_empty() {
                    rename.from.clone()
                } else {
                    rename.from.join(rest)
                };
            } else if path.starts_with(&rename.from) {
                return None;
            }
        }
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use manderrow_resolver::{Cause, Change, Plan, Reason, Source, State};
    use manderrow_types::mods::ModIdBuf;
    use packed_semver::Version;
    use tempfile::TempDir;

    use super::{renames, ModManifest, Package, Staged};
    use crate::profiles::transaction::{self, Journal, Rename, RunError, STAGING_FOLDER};

    fn state(version: &str, enabled: bool, reason: Reason) -> State {
        State {
            version: Version::from_str(version).unwrap(),
            enabled,
            reason,
            source: Source::Index,
        }
    }

    fn change(from: Option<State>, to: Option<State>) -> Change {
        Change {
            id: ModIdBuf::new("A", "Mod"),
            from,
            to,
            cause: Cause::Requested,
            download: None,
        }
    }

    fn manifest() -> ModManifest {
        serde_json::from_value(serde_json::json!({
            "name": "Mod",
            "owner": "A",
            "date_created": "2025-01-01T00:00:00Z",
            "is_deprecated": false,
            "has_nsfw_content": false,
            "categories": [],
            "version": {
                "description": "",
                "version_number": "1.0.0",
                "dependencies": [],
                "downloads": 0,
                "date_created": "2025-01-01T00:00:00Z",
                "is_active": true,
                "file_size": 0,
            },
        }))
        .unwrap()
    }

    fn package() -> Staged {
        Staged::Package {
            source: Package::Local {
                path: "A-Mod.zip".into(),
            },
            manifest: manifest(),
        }
    }

    fn write(root: &Path, path: &str, contents: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn read(root: &Path, path: &str) -> Option<String> {
        std::fs::read_to_string(root.join(path)).ok()
    }

    /// Lays out version 1 of the mod as it's installed, enabled.
    fn install(profile: &Path) {
        write(profile, "mods/A-Mod/plugin.dll", "1");
        write(profile, "mods/A-Mod/manderrow_mod.json", "old");
        write(profile, "patchers/A-Mod/patcher.dll", "1");
    }

    struct Staging {
        profile: TempDir,
        staging: PathBuf,
        journal: Journal,
    }

    /// A profile with a change staged in it, with the profile and the staging folder laid out by
    /// `lay_out`, and the change's journal.
    fn stage(change: Change, staged: Staged, lay_out: impl FnOnce(&Path, &Path)) -> Staging {
        let profile = tempfile::tempdir().unwrap();
        let staging = profile.path().join(STAGING_FOLDER).join("change");
        std::fs::create_dir_all(&staging).unwrap();
        lay_out(profile.path(), &staging);
        let plan = Plan {
            changes: vec![change],
            ..Plan::default()
        };
        let journal = renames(profile.path(), &staging, &plan, &[staged]).unwrap();
        Staging {
            profile,
            staging,
            journal,
        }
    }

    impl Staging {
        fn run(&self) -> Result<(), RunError> {
            let log = slog::Logger::root(slog::Discard, slog::o!());
            transaction::run(&log, self.profile.path(), &self.staging, &self.journal)
        }

        /// Makes the change, which leaves no staging folder, and returns the profile.
        fn make(self) -> TempDir {
            self.run().unwrap();
            assert!(!self.staging.exists());
            self.profile
        }
    }

    #[test]
    fn an_update_replaces_the_mods_folders() {
        let change = change(
            Some(state("1.0.0", true, Reason::Explicit)),
            Some(state("2.0.0", true, Reason::Explicit)),
        );
        let profile = stage(change, package(), |profile, staging| {
            install(profile);
            write(staging, "new/0/mods/plugin.dll", "2");
        })
        .make();
        let profile = profile.path();
        assert_eq!(read(profile, "mods/A-Mod/plugin.dll").as_deref(), Some("2"));
        assert!(
            !profile.join("patchers/A-Mod").exists(),
            "the new version has no patchers"
        );
    }

    #[test]
    fn a_new_disabled_mod_is_installed_disabled() {
        let change = change(None, Some(state("1.0.0", false, Reason::Explicit)));
        let profile = stage(change, package(), |_, staging| {
            write(staging, "new/0/mods/plugin.dll", "1");
            write(staging, "new/0/patchers/patcher.dll", "1");
        })
        .make();
        let profile = profile.path();
        assert_eq!(
            read(profile, "disabled/mods/A-Mod/plugin.dll").as_deref(),
            Some("1")
        );
        assert_eq!(
            read(profile, "disabled/patchers/A-Mod/patcher.dll").as_deref(),
            Some("1")
        );
        assert!(!profile.join("mods/A-Mod").exists());
    }

    fn disable_and_make_explicit() -> Staging {
        let change = change(
            Some(state("1.0.0", true, Reason::Dependency)),
            Some(state("1.0.0", false, Reason::Explicit)),
        );
        stage(change, Staged::Manifest(manifest()), |profile, staging| {
            install(profile);
            write(staging, "new/0/manderrow_mod.json", "new");
        })
    }

    #[test]
    fn disabling_moves_the_folders_and_rewrites_the_manifest() {
        let profile = disable_and_make_explicit().make();
        let profile = profile.path();
        assert_eq!(
            read(profile, "disabled/mods/A-Mod/plugin.dll").as_deref(),
            Some("1")
        );
        let manifest = read(profile, "disabled/mods/A-Mod/manderrow_mod.json");
        assert_eq!(manifest.as_deref(), Some("new"));
        assert_eq!(
            read(profile, "disabled/patchers/A-Mod/patcher.dll").as_deref(),
            Some("1")
        );
        assert!(!profile.join("mods/A-Mod").exists());
        assert!(!profile.join("patchers/A-Mod").exists());
    }

    #[test]
    fn a_rewritten_manifest_is_put_back_if_the_change_fails() {
        let mut staging = disable_and_make_explicit();
        staging.journal.renames.push(Rename {
            from: "missing".into(),
            to: "mods/B-Mod".into(),
        });
        assert!(matches!(staging.run(), Err(RunError::Undone(_))));
        let profile = staging.profile.path();
        assert_eq!(
            read(profile, "mods/A-Mod/manderrow_mod.json").as_deref(),
            Some("old")
        );
        assert_eq!(
            read(profile, "patchers/A-Mod/patcher.dll").as_deref(),
            Some("1")
        );
        assert!(!profile.join("disabled/mods/A-Mod").exists());
    }

    #[test]
    fn a_removal_removes_the_mods_folders() {
        let change = change(Some(state("1.0.0", true, Reason::Explicit)), None);
        let profile = stage(change, Staged::Nothing, |profile, _| install(profile)).make();
        assert!(!profile.path().join("mods/A-Mod").exists());
        assert!(!profile.path().join("patchers/A-Mod").exists());
    }

    #[test]
    fn configuration_is_added_but_never_replaced() {
        let change = change(None, Some(state("1.0.0", true, Reason::Explicit)));
        let profile = stage(change, package(), |profile, staging| {
            write(profile, "config/Kept.cfg", "user");
            write(staging, "new/0/mods/plugin.dll", "1");
            write(staging, "new/0/config/Kept.cfg", "package");
            write(staging, "new/0/config/Mod/New.cfg", "package");
        })
        .make();
        let profile = profile.path();
        assert_eq!(read(profile, "config/Kept.cfg").as_deref(), Some("user"));
        assert_eq!(
            read(profile, "config/Mod/New.cfg").as_deref(),
            Some("package")
        );
        assert!(!profile.join("mods/A-Mod/config").exists());
    }

    #[test]
    fn what_an_old_uninstall_left_is_moved_out_of_the_way() {
        let change = change(None, Some(state("1.0.0", true, Reason::Explicit)));
        let profile = stage(change, package(), |profile, staging| {
            write(profile, "mods/A-Mod/left.txt", "left");
            write(staging, "new/0/mods/plugin.dll", "1");
        })
        .make();
        let profile = profile.path();
        assert_eq!(read(profile, "mods/A-Mod/plugin.dll").as_deref(), Some("1"));
        // staging copies it into the package, which this doesn't
        assert!(!profile.join("mods/A-Mod/left.txt").exists());
    }
}
