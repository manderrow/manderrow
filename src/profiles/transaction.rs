//! Changes to a profile's files that are made all at once or not at all, even if the app stops
//! partway through one.
//!
//! A change is staged in a folder of the profile's staging folder, then made by renaming files
//! and folders within the profile, which is quick, and can't fail halfway through any one of
//! them. Before it renames anything, it writes the renames to make in its journal, so that what
//! it did can be undone whenever it stops, from which side of each rename its file is on. Once
//! it has made them all, it's committed, and its staging folder, with what it replaced, is
//! deleted.
//!
//! A profile's staging folder is inside it so that it's on the same file system as the rest of
//! it, which renaming needs.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _, Result};
use slog::{debug, error, warn};

use super::{DISABLED_FOLDER, MODS_FOLDER, PATCHERS_FOLDER};
use crate::util::IoErrorKindExt as _;

/// The folder of a profile's staged changes, which the game doesn't look in.
pub const STAGING_FOLDER: &str = ".staging";

const JOURNAL_FILE_NAME: &str = "journal.json";
/// The file whose presence marks a change as committed.
const COMMITTED_FILE_NAME: &str = "committed";

/// A rename of a file or folder within a profile, by paths relative to it.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct Rename {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// The renames that make a change, in order.
#[derive(Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct Journal {
    pub renames: Vec<Rename>,
}

/// How a change that failed was left.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// It was undone.
    #[error(transparent)]
    Undone(anyhow::Error),
    /// It couldn't all be undone, so its staging folder is kept, which has what it replaced.
    #[error(
        "{error:#}. Some of the change couldn't be undone; what it replaced is in {staging:?}"
    )]
    Stuck {
        error: anyhow::Error,
        staging: PathBuf,
    },
}

/// Makes the change staged in `staging`, a folder of `profile`'s staging folder, by the renames
/// in `journal`: all of them, or none, which leaves the profile as it was. The staging folder is
/// deleted afterwards, unless the change couldn't be undone. It blocks.
pub fn run(
    log: &slog::Logger,
    profile: &Path,
    staging: &Path,
    journal: &Journal,
) -> Result<(), RunError> {
    write_journal(staging, journal).map_err(RunError::Undone)?;
    for (done, step) in journal.renames.iter().enumerate() {
        if let Err(e) = rename(profile, step) {
            return Err(undo_and_clean_up(
                log,
                profile,
                staging,
                &journal.renames[..done],
                e,
            ));
        }
    }
    if let Err(e) = commit(staging) {
        return Err(undo_and_clean_up(
            log,
            profile,
            staging,
            &journal.renames,
            e,
        ));
    }
    debug!(log, "Committed the change staged in {staging:?}");
    if remove_staging(log, staging) {
        // as no other change is being made, the staging folder is left empty
        if let Some(root) = staging.parent() {
            _ = std::fs::remove_dir(root);
        }
    }
    Ok(())
}

fn undo_and_clean_up(
    log: &slog::Logger,
    profile: &Path,
    staging: &Path,
    done: &[Rename],
    error: anyhow::Error,
) -> RunError {
    if undo(log, profile, done) {
        remove_staging(log, staging);
        RunError::Undone(error)
    } else {
        RunError::Stuck {
            error,
            staging: staging.to_owned(),
        }
    }
}

/// Finishes or undoes the changes to a profile that were left partway through, as when the app
/// stopped, and cleans up after the installer of earlier versions of the app, which staged
/// changes beside the mods they changed. The profile must be locked. It blocks.
pub fn recover(log: &slog::Logger, profile: &Path) -> Result<()> {
    let mut stuck = Vec::new();
    let staging_root = profile.join(STAGING_FOLDER);
    let entries = match std::fs::read_dir(&staging_root) {
        Ok(entries) => Some(entries),
        Err(e) if e.is_not_found() => None,
        Err(e) => return Err(e).with_context(|| format!("Failed to read {staging_root:?}")),
    };
    for entry in entries.into_iter().flatten() {
        let staging = entry?.path();
        if !recover_change(log, profile, &staging) {
            stuck.push(staging);
        }
    }
    for folder in [MODS_FOLDER, PATCHERS_FOLDER] {
        for root in [profile.to_owned(), profile.join(DISABLED_FOLDER)] {
            recover_legacy(log, &root.join(folder));
        }
    }
    if !stuck.is_empty() {
        bail!("Some changes to the profile couldn't be undone; what they replaced is in {stuck:?}");
    }
    Ok(())
}

/// Finishes or undoes one change. Returns whether its staging folder could be removed.
fn recover_change(log: &slog::Logger, profile: &Path, staging: &Path) -> bool {
    if staging.join(COMMITTED_FILE_NAME).exists() {
        warn!(log, "Cleaning up after a committed change in {staging:?}");
    } else {
        match read_journal(staging) {
            Ok(Some(journal)) => {
                warn!(log, "Undoing an unfinished change staged in {staging:?}");
                if !undo(log, profile, &journal.renames) {
                    return false;
                }
            }
            // never begun
            Ok(None) => {}
            Err(e) => {
                error!(
                    log,
                    "Unable to read the journal of the change staged in {staging:?}: {e:#}"
                );
                return false;
            }
        }
    }
    remove_staging(log, staging)
}

/// Undoes the renames that were made, in reverse: those whose files are where they were renamed
/// to and not where they were. Returns whether all of them were undone.
fn undo(log: &slog::Logger, profile: &Path, renames: &[Rename]) -> bool {
    let mut undone = true;
    for step in renames.iter().rev() {
        let (from, to) = (profile.join(&step.from), profile.join(&step.to));
        if from.symlink_metadata().is_ok() || to.symlink_metadata().is_err() {
            continue;
        }
        let reverse = Rename {
            from: step.to.clone(),
            to: step.from.clone(),
        };
        if let Err(e) = rename(profile, &reverse) {
            error!(
                log,
                "Unable to undo the rename of {from:?} to {to:?}: {e:#}"
            );
            undone = false;
        }
    }
    undone
}

fn rename(profile: &Path, step: &Rename) -> Result<()> {
    let (from, to) = (profile.join(&step.from), profile.join(&step.to));
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("Failed to create {parent:?}"))?;
    }
    std::fs::rename(&from, &to).with_context(|| format!("Failed to move {from:?} to {to:?}"))
}

fn write_journal(staging: &Path, journal: &Journal) -> Result<()> {
    let path = staging.join(JOURNAL_FILE_NAME);
    let temp = path.with_extension("json.tmp");
    let json = serde_json::to_vec(journal).context("Failed to encode the change's journal")?;
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(&json)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temp, &path).with_context(|| format!("Failed to write {path:?}"))
}

fn read_journal(staging: &Path) -> Result<Option<Journal>> {
    match std::fs::read(staging.join(JOURNAL_FILE_NAME)) {
        Ok(json) => Ok(Some(serde_json::from_slice(&json)?)),
        Err(e) if e.is_not_found() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn commit(staging: &Path) -> Result<()> {
    let path = staging.join(COMMITTED_FILE_NAME);
    std::fs::File::create(&path)
        .and_then(|file| file.sync_all())
        .with_context(|| format!("Failed to write {path:?}"))
}

/// Removes a change's staging folder. Returns whether it could.
fn remove_staging(log: &slog::Logger, staging: &Path) -> bool {
    match std::fs::remove_dir_all(staging) {
        Ok(()) => true,
        Err(e) if e.is_not_found() => true,
        Err(e) => {
            error!(log, "Unable to remove {staging:?}: {e}");
            false
        }
    }
}

/// Cleans up a folder of a profile's mods after the installer of earlier versions of the app,
/// which replaced a mod's folder `Owner-Name` by renaming it to `.tbd-XXXXXX-Owner-Name` and
/// renaming its replacement, extracted to `.tmpXXXXXX`, into place. A replaced folder is put back
/// if its replacement isn't there, and removed otherwise.
fn recover_legacy(log: &slog::Logger, folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let path = entry.path();
        let result = if let Some(rest) = name.strip_prefix(".tbd-") {
            // after the random part and its `-`
            let Some((_, original)) = rest.split_once('-') else {
                continue;
            };
            let original = folder.join(original);
            if original.symlink_metadata().is_ok() {
                warn!(log, "Removing {path:?}, which {original:?} replaced");
                remove(&path)
            } else {
                warn!(log, "Restoring {original:?} from {path:?}");
                std::fs::rename(&path, &original)
            }
        } else if name.starts_with(".tmp") {
            warn!(log, "Removing {path:?}, which an installation left");
            remove(&path)
        } else {
            continue;
        };
        if let Err(e) = result {
            error!(log, "Unable to clean up {path:?}: {e}");
        }
    }
}

fn remove(path: &Path) -> std::io::Result<()> {
    if path.symlink_metadata()?.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{recover, run, Journal, Rename, RunError, STAGING_FOLDER};

    fn log() -> slog::Logger {
        slog::Logger::root(slog::Discard, slog::o!())
    }

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn read(path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn rename(from: &str, to: &str) -> Rename {
        Rename {
            from: from.into(),
            to: to.into(),
        }
    }

    /// A profile with version 1 of a mod installed, and version 2 staged to replace it.
    fn profile_with_update() -> (tempfile::TempDir, std::path::PathBuf, Journal) {
        let profile = tempfile::tempdir().unwrap();
        let staging = profile.path().join(STAGING_FOLDER).join("change");
        write(&profile.path().join("mods/A-Mod/plugin.dll"), "1");
        write(&staging.join("new/0/mods/plugin.dll"), "2");
        let journal = Journal {
            renames: vec![
                rename("mods/A-Mod", ".staging/change/old/0/mods"),
                rename(".staging/change/new/0/mods", "mods/A-Mod"),
            ],
        };
        (profile, staging, journal)
    }

    #[test]
    fn a_change_is_made_and_its_staging_removed() {
        let (profile, staging, journal) = profile_with_update();
        run(&log(), profile.path(), &staging, &journal).unwrap();
        assert_eq!(
            read(&profile.path().join("mods/A-Mod/plugin.dll")).as_deref(),
            Some("2")
        );
        assert!(!profile.path().join(STAGING_FOLDER).exists());
    }

    #[test]
    fn a_change_that_fails_is_undone() {
        let (profile, staging, mut journal) = profile_with_update();
        journal
            .renames
            .push(rename(".staging/change/missing", "mods/B-Mod"));
        let error = run(&log(), profile.path(), &staging, &journal).unwrap_err();
        assert!(matches!(error, RunError::Undone(_)), "{error}");
        assert_eq!(
            read(&profile.path().join("mods/A-Mod/plugin.dll")).as_deref(),
            Some("1")
        );
        assert!(!staging.exists());
    }

    #[test]
    fn a_change_left_partway_is_undone() {
        let (profile, staging, journal) = profile_with_update();
        super::write_journal(&staging, &journal).unwrap();
        // as if the app stopped after the first rename
        super::rename(profile.path(), &journal.renames[0]).unwrap();
        assert!(!profile.path().join("mods/A-Mod").exists());

        recover(&log(), profile.path()).unwrap();
        assert_eq!(
            read(&profile.path().join("mods/A-Mod/plugin.dll")).as_deref(),
            Some("1")
        );
        assert!(!staging.exists());
    }

    #[test]
    fn a_committed_change_is_cleaned_up() {
        let (profile, staging, journal) = profile_with_update();
        super::write_journal(&staging, &journal).unwrap();
        for step in &journal.renames {
            super::rename(profile.path(), step).unwrap();
        }
        super::commit(&staging).unwrap();

        recover(&log(), profile.path()).unwrap();
        assert_eq!(
            read(&profile.path().join("mods/A-Mod/plugin.dll")).as_deref(),
            Some("2")
        );
        assert!(!staging.exists());
    }

    #[test]
    fn the_old_installers_leftovers_are_cleaned_up() {
        let profile = tempfile::tempdir().unwrap();
        let mods = profile.path().join("mods");
        // replaced, with its replacement in place
        write(&mods.join(".tbd-AbC123-A-Mod/plugin.dll"), "old");
        write(&mods.join("A-Mod/plugin.dll"), "new");
        // replaced, without its replacement
        write(&mods.join(".tbd-XyZ789-B-Mod/plugin.dll"), "old");
        // extracted, never moved into place
        write(&mods.join(".tmpQwErTy/plugin.dll"), "new");

        recover(&log(), profile.path()).unwrap();
        let mut names = std::fs::read_dir(&mods)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["A-Mod", "B-Mod"]);
        assert_eq!(read(&mods.join("A-Mod/plugin.dll")).as_deref(), Some("new"));
        assert_eq!(read(&mods.join("B-Mod/plugin.dll")).as_deref(), Some("old"));
    }
}
