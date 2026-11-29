//! Where the files of a mod's package go in a profile.
//!
//! Packages are made for r2modman, which places their files by the rules in
//! <https://github.com/ebkr/r2modmanPlus/wiki/Structuring-your-Thunderstore-package>, as Gale
//! does too, so they're placed by the same rules here:
//!
//! - The first folder in a file's path named `plugins`, `patchers`, or `config`, in any case,
//!   decides where it goes: into the mod's own folder, its folder of patchers, or the profile's
//!   configuration, with the folders before it, like `BepInEx`, left out.
//! - A file in none of those goes into the mod's own folder, without the folders it's in.
//!
//! Unlike r2modman, a `core` or `monomod` folder is kept whole in the mod's own folder, since
//! profiles have no BepInEx of their own to put its files in.

use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, Result};
use slog::warn;
use walkdir::WalkDir;

use super::{CONFIG_FOLDER, MODS_FOLDER, PATCHERS_FOLDER};

/// The part of a profile that a file of a package goes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The mod's own folder, which BepInEx loads plugins from.
    Plugins,
    /// The mod's folder of patchers, which BepInEx loads before the game.
    Patchers,
    /// The profile's configuration, which all of its mods share.
    Config,
}

impl Part {
    /// The folder of the part, in a profile and in a staged package.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Plugins => MODS_FOLDER,
            Self::Patchers => PATCHERS_FOLDER,
            Self::Config => CONFIG_FOLDER,
        }
    }
}

/// Where a file of a package goes, by its path in the package: the part, and its path in it.
/// `None` for a path that doesn't stay within the package.
pub fn place(path: &Path) -> Option<(Part, PathBuf)> {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => components.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let (file, folders) = components.split_last()?;
    for (i, folder) in folders.iter().enumerate() {
        let Some(name) = folder.to_str().map(str::to_ascii_lowercase) else {
            continue;
        };
        let (part, rest) = match name.as_str() {
            "plugins" => (Part::Plugins, i + 1),
            "patchers" => (Part::Patchers, i + 1),
            "config" => (Part::Config, i + 1),
            "core" | "monomod" => (Part::Plugins, i),
            _ => continue,
        };
        return Some((part, components[rest..].iter().collect()));
    }
    Some((Part::Plugins, PathBuf::from(file)))
}

/// Moves the files of the package extracted to `package` into a folder of `staged` for each part
/// they go in, as [`Part::folder`] names it. Where two would go to the same path, the first, by
/// their paths in the package, is kept. It blocks.
pub fn lay_out(log: &slog::Logger, package: &Path, staged: &Path) -> Result<()> {
    let files = WalkDir::new(package)
        .sort_by_file_name()
        .into_iter()
        .filter(|entry| !entry.as_ref().is_ok_and(|entry| entry.file_type().is_dir()))
        .map(|entry| entry.map(walkdir::DirEntry::into_path))
        .collect::<Result<Vec<_>, _>>()?;
    for file in files {
        let path = file.strip_prefix(package)?;
        let Some((part, placed)) = place(path) else {
            warn!(log, "Leaving out {path:?}, which isn't within the package");
            continue;
        };
        let target = staged.join(part.folder()).join(placed);
        if target.symlink_metadata().is_ok() {
            warn!(
                log,
                "Leaving out {path:?}, as another file of the package goes to {target:?}"
            );
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(&file, &target)
            .with_context(|| format!("Failed to move {file:?} to {target:?}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{lay_out, place, Part};

    #[track_caller]
    fn placed(path: &str) -> (Part, PathBuf) {
        place(Path::new(path)).unwrap()
    }

    #[test]
    fn files_go_where_their_folders_say() {
        assert_eq!(
            placed("BepInEx/plugins/Mod/Mod.dll"),
            (Part::Plugins, "Mod/Mod.dll".into())
        );
        assert_eq!(placed("plugins/Mod.dll"), (Part::Plugins, "Mod.dll".into()));
        assert_eq!(placed("Plugins/Mod.dll"), (Part::Plugins, "Mod.dll".into()));
        assert_eq!(
            placed("BepInEx/patchers/P/P.dll"),
            (Part::Patchers, "P/P.dll".into())
        );
        assert_eq!(placed("patchers/P.dll"), (Part::Patchers, "P.dll".into()));
        assert_eq!(
            placed("BepInEx/config/Mod.cfg"),
            (Part::Config, "Mod.cfg".into())
        );
        assert_eq!(
            placed("config/Mod/Settings.cfg"),
            (Part::Config, "Mod/Settings.cfg".into())
        );
        assert_eq!(
            placed("Wrapper/plugins/Mod.dll"),
            (Part::Plugins, "Mod.dll".into())
        );
    }

    #[test]
    fn the_first_of_those_folders_decides() {
        let path = "plugins/Mod/config/Settings.json";
        assert_eq!(
            placed(path),
            (Part::Plugins, "Mod/config/Settings.json".into())
        );
    }

    #[test]
    fn other_files_go_in_the_mods_folder_without_theirs() {
        assert_eq!(
            placed("manifest.json"),
            (Part::Plugins, "manifest.json".into())
        );
        assert_eq!(placed("Mod.dll"), (Part::Plugins, "Mod.dll".into()));
        assert_eq!(
            placed("assets/sounds/boom.wav"),
            (Part::Plugins, "boom.wav".into())
        );
        // a file is never taken for a folder
        assert_eq!(placed("config"), (Part::Plugins, "config".into()));
    }

    #[test]
    fn core_and_monomod_folders_are_kept_whole() {
        assert_eq!(
            placed("BepInEx/core/Lib.dll"),
            (Part::Plugins, "core/Lib.dll".into())
        );
        let path = "BepInEx/monomod/Mod.mm.dll";
        assert_eq!(placed(path), (Part::Plugins, "monomod/Mod.mm.dll".into()));
    }

    #[test]
    fn paths_that_leave_the_package_arent_placed() {
        assert_eq!(place(Path::new("../evil.dll")), None);
        assert_eq!(place(Path::new("/etc/evil.dll")), None);
    }

    #[test]
    fn a_package_is_laid_out_by_part() {
        let root = tempfile::tempdir().unwrap();
        let (package, staged) = (root.path().join("package"), root.path().join("staged"));
        for (path, contents) in [
            ("manifest.json", "{}"),
            ("BepInEx/plugins/Mod.dll", "plugin"),
            ("BepInEx/patchers/Preloader.dll", "patcher"),
            ("BepInEx/config/Mod.cfg", "config"),
            ("assets/Mod.dll", "duplicate"),
        ] {
            let path = package.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }
        let log = slog::Logger::root(slog::Discard, slog::o!());
        lay_out(&log, &package, &staged).unwrap();

        let read = |path: &str| std::fs::read_to_string(staged.join(path)).ok();
        assert_eq!(read("mods/manifest.json").as_deref(), Some("{}"));
        assert_eq!(read("patchers/Preloader.dll").as_deref(), Some("patcher"));
        assert_eq!(read("config/Mod.cfg").as_deref(), Some("config"));
        // `BepInEx` sorts before `assets`, so its copy is kept
        assert_eq!(read("mods/Mod.dll").as_deref(), Some("plugin"));
    }
}
