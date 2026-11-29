//! The mod index as the resolver sees it.

use manderrow_resolver::{Dependency, Index, Package, PackageVersion};
use manderrow_types::mods::ModId;
use manderrow_types::util::rkyv::InternedString;
use packed_semver::Version;

use super::MemoryModIndex;

/// BepInEx's pack, which profiles don't install like a mod: Manderrow installs BepInEx itself to
/// launch a game with mods.
pub const BEP_IN_EX_PACK: ModId<'static> = ModId {
    owner: InternedString("BepInEx"),
    name: InternedString("BepInExPack"),
};

/// The mods that a mod depends on, from how Thunderstore lists them, like `Owner-Name-1.2.3`,
/// but for BepInEx's pack. Those that can't be parsed are left out.
pub fn parse_dependencies<'a>(specs: impl IntoIterator<Item = &'a str>) -> Vec<Dependency> {
    specs
        .into_iter()
        .filter_map(|spec| match Dependency::parse(spec) {
            Ok(dependency) => (dependency.id.as_id() != BEP_IN_EX_PACK).then_some(dependency),
            Err(e) => {
                slog_scope::warn!("Ignoring an invalid dependency: {e}");
                None
            }
        })
        .collect()
}

impl Index for MemoryModIndex {
    fn package(&self, id: ModId<'_>) -> Option<Package> {
        let m = self.find(id)?;
        Some(Package {
            versions: m.versions.iter().map(|v| v.version_number.get()).collect(),
            deprecated: m.is_deprecated,
        })
    }

    fn version(&self, id: ModId<'_>, version: Version) -> Option<PackageVersion> {
        let listed = self
            .find(id)?
            .versions
            .iter()
            .find(|v| v.version_number.get() == version)?;
        Some(PackageVersion {
            dependencies: parse_dependencies(listed.dependencies.iter().map(|d| &**d)),
            size: listed.file_size.to_native(),
        })
    }
}
