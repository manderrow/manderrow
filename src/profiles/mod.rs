mod changes;
mod layout;
mod local;
mod mods;
mod transaction;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use crate::app::AppHandle;
use anyhow::{bail, Context as _, Result};
use manderrow_paths::local_data_dir;
use manderrow_resolver::Request;
use manderrow_types::mods::ModIdBuf;
use packed_semver::Version;
use parking_lot::Mutex;
use slog::error;
use smol_str::SmolStr;
use tokio::sync::OwnedMutexGuard;
use uuid::Uuid;

pub use changes::{apply_changes, plan_changes, ApplyError, ChangeSet, Confirmation};
pub use local::LocalPackage;
pub use mods::{ManifestVersion, ProfileMod, DISABLED_FOLDER};

use crate::tasks;
use crate::util::{hyphenated_uuid, IoErrorKindExt as _};

pub static PROFILES_DIR: LazyLock<PathBuf> = LazyLock::new(|| local_data_dir().join("profiles"));

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: SmolStr,
    pub game: SmolStr,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug)]
pub struct ProfileWithId {
    pub id: Uuid,
    pub metadata: Profile,
}

#[derive(Debug, thiserror::Error)]
pub enum ReadProfileError {
    #[error("failed to read profile.json: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse profile.json: {0}")]
    Decoding(#[from] serde_json::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum WriteProfileError {
    #[error("failed to write profile.json: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to encode profile.json: {0}")]
    Encoding(#[from] serde_json::Error),
}

pub async fn read_profile_file(path: &Path) -> Result<Profile, ReadProfileError> {
    Ok(serde_json::from_slice(&tokio::fs::read(path).await?)?)
}

pub async fn write_profile_file(path: &Path, metadata: &Profile) -> Result<(), WriteProfileError> {
    tokio::fs::write(path, serde_json::to_vec(metadata)?).await?;
    Ok(())
}

pub async fn read_profile(id: Uuid) -> Result<Profile, ReadProfileError> {
    let mut path = profile_path(id);
    path.push("profile.json");
    read_profile_file(&path).await
}

pub async fn write_profile(id: Uuid, metadata: &Profile) -> Result<(), WriteProfileError> {
    let mut path = profile_path(id);
    path.push("profile.json");
    write_profile_file(&path, metadata).await
}

pub fn profile_path(id: Uuid) -> PathBuf {
    PROFILES_DIR.join(hyphenated_uuid!(id))
}

/// Keeps other changes from being made to a profile's files until it's dropped.
pub struct ProfileLock(#[allow(unused)] OwnedMutexGuard<()>);

fn profile_lock(id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Default::default);
    LOCKS.lock().entry(id).or_default().clone()
}

/// Waits for any other change to a profile's files to finish, then keeps others from starting
/// until the lock is dropped. Changes to its mods would otherwise replace the same folders at
/// once, and undo each other's changes as they're rolled back.
pub async fn lock_profile(id: Uuid) -> ProfileLock {
    ProfileLock(profile_lock(id).lock_owned().await)
}

/// Locks a profile as [`lock_profile`] does, unless another change is being made to it.
pub fn try_lock_profile(id: Uuid) -> Option<ProfileLock> {
    profile_lock(id).try_lock_owned().ok().map(ProfileLock)
}

/// Finishes or undoes the change to a profile that was left partway through, as when the app
/// stopped during one. The profile must be locked.
pub async fn recover(log: &slog::Logger, profile: &Path) -> Result<()> {
    let (log, profile) = (log.clone(), profile.to_owned());
    tokio::task::spawn_blocking(move || transaction::recover(&log, &profile)).await?
}

/// The mods installed in a profile, enabled or not. A change left partway through is finished or
/// undone first, unless another change is being made, which will have.
pub async fn get_profile_mods(id: Uuid) -> Result<Vec<ProfileMod>> {
    let path = profile_path(id);
    if let Some(_lock) = try_lock_profile(id) {
        let log = slog_scope::logger();
        if let Err(e) = recover(&log, &path).await {
            error!(log, "Unable to recover the profile {id}: {e:#}");
        }
    }
    mods::read_profile_mods(&path).await
}

pub async fn get_profiles() -> Result<Vec<ProfileWithId>> {
    let log = slog_scope::logger();

    let mut profiles = Vec::new();
    let mut iter = match tokio::fs::read_dir(&*PROFILES_DIR).await {
        Ok(t) => t,
        Err(e) if e.is_not_found() => return Ok(Vec::new()),
        Err(e) => return Err(e).context("Failed to read profiles directory")?,
    };
    while let Some(e) = iter
        .next_entry()
        .await
        .context("Failed to read profiles directory")?
    {
        let mut path = e.path();
        let Some(id) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if id.len() != 36 {
            continue;
        }
        let Ok(id) = Uuid::try_parse(id) else {
            continue;
        };
        path.push("profile.json");
        let metadata = match read_profile_file(&path).await {
            Ok(t) => t,
            Err(ReadProfileError::Io(e)) if e.is_not_found() => continue,
            Err(e) => {
                error!(log, "Unable to read profile metadata from {path:?}: {e}");
                continue;
            }
        };
        profiles.push(ProfileWithId { id, metadata });
    }
    Ok(profiles)
}

pub async fn create_profile(game: SmolStr, name: SmolStr) -> Result<Uuid> {
    tokio::fs::create_dir_all(&*PROFILES_DIR)
        .await
        .context("Failed to create profiles directory")?;
    let id = Uuid::new_v4();
    let mut path = profile_path(id);
    tokio::fs::create_dir(&path)
        .await
        .context("Failed to create profile directory")?;
    path.push("profile.json");
    write_profile_file(
        &path,
        &Profile {
            name,
            game,
            pinned: false,
        },
    )
    .await
    .context("Failed to write profile metadata")?;
    Ok(id)
}

pub async fn delete_profile(id: Uuid) -> Result<()> {
    let _lock = lock_profile(id).await;
    let path = profile_path(id);
    tokio::fs::remove_dir_all(&path)
        .await
        .context("Failed to delete profile directory")?;
    Ok(())
}

pub const MODS_FOLDER: &str = "mods";
pub const CONFIG_FOLDER: &str = "config";
pub const PATCHERS_FOLDER: &str = "patchers";

/// Installs a version of a mod in a profile, with the mods it depends on, as the game's fetched
/// mod index lists them, without asking about the other changes that takes, but for removing
/// mods, which it doesn't. `task_id` is the installation's task, whose first download is the
/// mod's.
pub async fn install_profile_mod(
    app: &AppHandle,
    id: Uuid,
    owner: &str,
    name: &str,
    version: Version,
    task_id: tasks::Id,
) -> Result<()> {
    let changes = ChangeSet {
        requests: vec![Request::Install {
            id: ModIdBuf::new(owner, name),
            version: Some(version),
        }],
        ..ChangeSet::default()
    };
    let plan = apply_changes(
        app,
        id,
        &changes,
        Confirmation::Unasked,
        task_id,
        &|_, _| {},
    )
    .await?;
    if let Some(skipped) = plan.skipped.first() {
        bail!("{skipped}");
    }
    Ok(())
}

/// Uninstalls a mod from a profile, leaving the mods it depends on.
pub async fn uninstall_profile_mod(
    app: &AppHandle,
    id: Uuid,
    owner: &str,
    name: &str,
) -> Result<()> {
    let changes = ChangeSet {
        requests: vec![Request::Remove {
            id: ModIdBuf::new(owner, name),
        }],
        ..ChangeSet::default()
    };
    let task_id = tasks::allocate_task();
    apply_changes(
        app,
        id,
        &changes,
        Confirmation::Unasked,
        task_id,
        &|_, _| {},
    )
    .await?;
    Ok(())
}
