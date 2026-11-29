//! Mods installed from files, rather than from the mod index.

use std::io::Read as _;
use std::path::PathBuf;

use anyhow::{bail, Context as _, Result};
use chrono::{DateTime, Utc};
use manderrow_resolver::{Reason, Request, Source};
use manderrow_types::mods::{ModIdBuf, Timestamp};
use packed_semver::Version;

use super::mods::{ManifestVersion, ModManifest};
use crate::mod_index::parse_dependencies;

/// A mod's package in a zip file, like those Thunderstore serves, to install from it.
#[derive(Debug, Clone)]
pub struct LocalPackage {
    pub path: PathBuf,
    /// What it's installed as.
    pub manifest: ModManifest,
}

/// The manifest that a Thunderstore package has, `manifest.json`.
#[derive(serde::Deserialize)]
struct PackageManifest {
    name: String,
    version_number: Version,
    #[serde(default)]
    website_url: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    dependencies: Vec<String>,
}

impl LocalPackage {
    /// Reads the manifest of a package in a zip file. A package's manifest doesn't say who owns
    /// it, which Thunderstore knows from who uploaded it, so it's given as `owner`.
    pub async fn read(path: PathBuf, owner: &str) -> Result<Self> {
        validate_name("owner", owner)?;
        let (package, size) = tokio::task::block_in_place(|| {
            let file = std::fs::File::open(&path)?;
            let size = file.metadata()?.len();
            let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))?;
            let mut json = Vec::new();
            archive
                .by_name("manifest.json")
                .context("The package has no manifest.json")?
                .read_to_end(&mut json)?;
            // as some editors write it
            let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&json);
            let package = serde_json::from_slice::<PackageManifest>(json)
                .context("The package's manifest.json is invalid")?;
            anyhow::Ok((package, size))
        })
        .with_context(|| format!("Unable to read the package {path:?}"))?;
        validate_name("name", &package.name)?;

        let now = now()?;
        let manifest = ModManifest {
            name: package.name,
            owner: owner.to_owned(),
            donation_link: None,
            date_created: now,
            is_deprecated: false,
            has_nsfw_content: false,
            categories: Vec::new(),
            version: ManifestVersion {
                description: package.description,
                version_number: package.version_number,
                dependencies: package.dependencies,
                downloads: 0,
                date_created: now,
                website_url: Some(package.website_url).filter(|url| !url.is_empty()),
                is_active: true,
                file_size: size,
            },
            reason: Reason::Explicit,
            source: Source::Local,
        };
        Ok(Self { path, manifest })
    }

    pub fn id(&self) -> ModIdBuf {
        self.manifest.id()
    }

    /// The request to install it.
    pub fn request(&self) -> Request {
        let version = &self.manifest.version;
        Request::InstallLocal {
            id: self.id(),
            version: version.version_number,
            dependencies: parse_dependencies(version.dependencies.iter().map(String::as_str)),
        }
    }
}

fn now() -> Result<Timestamp> {
    let since_epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let micros = i64::try_from(since_epoch.as_micros())?;
    let now = DateTime::<Utc>::from_timestamp_micros(micros).context("The clock is wrong")?;
    Ok(now.into())
}

/// Checks a mod's owner or name as Thunderstore does, which keeps it from being taken for
/// another, as its id is them joined by a hyphen, and safe to name its folder after.
fn validate_name(what: &str, name: &str) -> Result<()> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("Invalid mod {what} {name:?}: it may have only letters, digits, and underscores");
    }
    Ok(())
}
