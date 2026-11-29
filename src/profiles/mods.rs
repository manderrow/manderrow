//! The mods installed in a profile.
//!
//! An enabled mod's files are in the profile's `mods` and `patchers` folders, which the game
//! loads, and a disabled mod's are in the same folders inside its `disabled` folder, where the
//! game doesn't look for them. Each is in a folder named for the mod, `Owner-Name`, with the
//! mod's manifest in its `mods` folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use futures_util::stream::FuturesOrdered;
use futures_util::StreamExt as _;
use manderrow_resolver::{Installed, Reason, Source};
use manderrow_types::mods::{ArchivedModRef, ArchivedModVersionRef, ModIdBuf, Timestamp};
use manderrow_types::util::serde::empty_string_as_none;
use packed_semver::Version;

use super::MODS_FOLDER;
use crate::mod_index::parse_dependencies;
use crate::util::IoErrorKindExt as _;

/// The folder of a profile's disabled mods.
pub const DISABLED_FOLDER: &str = "disabled";

pub const MANIFEST_FILE_NAME: &str = "manderrow_mod.json";

/// The manifest of an installed mod: the mod and the installed version, as they were in the mod
/// index when it was installed, and how it was installed.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct ModManifest {
    pub name: String,
    pub owner: String,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub donation_link: Option<String>,
    pub date_created: Timestamp,
    pub is_deprecated: bool,
    pub has_nsfw_content: bool,
    pub categories: Vec<String>,
    pub version: ManifestVersion,
    /// Why it's installed. The mods installed before this was recorded count as the user's own,
    /// so that none of them are removed as unused.
    #[serde(default = "explicit")]
    pub reason: Reason,
    /// Where its package is from. The mods installed before this was recorded are all from the
    /// mod index.
    #[serde(default = "from_index")]
    pub source: Source,
}

impl ModManifest {
    /// The manifest of a version of a mod in the mod index.
    pub fn from_index(m: &ArchivedModRef, version: &ArchivedModVersionRef, reason: Reason) -> Self {
        Self {
            name: m.name.to_string(),
            owner: m.owner.to_string(),
            donation_link: m.donation_link.as_ref().map(|link| link.to_string()),
            date_created: m.date_created.into(),
            is_deprecated: m.is_deprecated,
            has_nsfw_content: m.has_nsfw_content,
            categories: m.categories.iter().map(|c| c.to_string()).collect(),
            version: ManifestVersion {
                description: version.description.to_string(),
                version_number: version.version_number.get(),
                dependencies: version.dependencies.iter().map(|d| d.to_string()).collect(),
                downloads: version.downloads.to_native(),
                date_created: version.date_created.into(),
                website_url: version.website_url.as_ref().map(|url| url.to_string()),
                is_active: version.is_active,
                file_size: version.file_size.to_native(),
            },
            reason,
            source: Source::Index,
        }
    }

    pub fn id(&self) -> ModIdBuf {
        ModIdBuf::new(&self.owner, &self.name)
    }
}

fn explicit() -> Reason {
    Reason::Explicit
}

fn from_index() -> Source {
    Source::Index
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct ManifestVersion {
    pub description: String,
    pub version_number: Version,
    pub dependencies: Vec<String>,
    pub downloads: u64,
    pub date_created: Timestamp,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub website_url: Option<String>,
    pub is_active: bool,
    pub file_size: u64,
}

/// A mod installed in a profile.
#[derive(Debug)]
pub struct ProfileMod {
    pub manifest: ModManifest,
    /// Whether the game loads it.
    pub enabled: bool,
}

impl ProfileMod {
    pub fn id(&self) -> ModIdBuf {
        self.manifest.id()
    }

    /// The mod as the resolver sees it.
    pub fn to_installed(&self) -> Installed {
        let manifest = &self.manifest;
        Installed {
            id: self.id(),
            version: manifest.version.version_number,
            dependencies: parse_dependencies(
                manifest.version.dependencies.iter().map(String::as_str),
            ),
            enabled: self.enabled,
            reason: manifest.reason,
            source: manifest.source,
        }
    }
}

/// The mods installed in the profile at `path`, enabled or not, by name, so that they keep their
/// order as they're enabled and disabled.
pub async fn read_profile_mods(path: &Path) -> Result<Vec<ProfileMod>> {
    let mut mods = read_mods(&path.join(MODS_FOLDER), true).await?;
    let disabled = read_mods(&path.join(DISABLED_FOLDER).join(MODS_FOLDER), false).await?;
    let enabled = mods.iter().map(ProfileMod::id).collect::<HashSet<_>>();
    for m in disabled {
        // the game loads the enabled copy, which a change would have replaced the other with
        if enabled.contains(&m.id()) {
            slog_scope::warn!("Mod {} is both enabled and disabled in {path:?}", m.id());
        } else {
            mods.push(m);
        }
    }
    mods.sort_by_cached_key(|m| {
        let manifest = &m.manifest;
        (manifest.name.to_lowercase(), manifest.owner.to_lowercase())
    });
    Ok(mods)
}

/// The mods in a folder of a profile's mods, in the order they're read.
async fn read_mods(folder: &Path, enabled: bool) -> Result<Vec<ProfileMod>> {
    let mut entries = match tokio::fs::read_dir(folder).await {
        Ok(entries) => entries,
        Err(e) if e.is_not_found() => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("Failed to read {folder:?}")),
    };
    let mut reads = FuturesOrdered::new();
    while let Some(entry) = entries
        .next_entry()
        .await
        .with_context(|| format!("Failed to read {folder:?}"))?
    {
        // what's hidden is being installed, or is what an installation replaced
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        if !entry.file_type().await?.is_dir() {
            continue;
        }
        let mut path = entry.path();
        path.push(MANIFEST_FILE_NAME);
        reads.push_back(tokio::task::spawn(read_manifest(path)));
    }
    let mut mods = Vec::new();
    while let Some(manifest) = reads.next().await {
        if let Some(manifest) = manifest?? {
            mods.push(ProfileMod { manifest, enabled });
        }
    }
    Ok(mods)
}

/// Reads a mod's manifest, which is `None` for a folder without one.
async fn read_manifest(path: PathBuf) -> Result<Option<ModManifest>> {
    let json = match tokio::fs::read(&path).await {
        Ok(json) => json,
        Err(e) if e.is_not_found() => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("Failed to read mod manifest {path:?}")),
    };
    serde_json::from_slice(&json)
        .map(Some)
        .with_context(|| format!("Invalid mod manifest {path:?}"))
}
