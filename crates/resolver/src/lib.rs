//! Works out what to change in a profile's mods to do what the user asks of them: which versions
//! to install, update, or remove for the mods they depend on, and which mods that would leave
//! broken.
//!
//! [`plan`] changes nothing itself. It reads the mods installed, and the mod index through
//! [`Index`], and returns a [`Plan`], which is the same every time for the same input, so that a
//! plan the user has confirmed can be planned again and compared when it's applied.
//!
//! A dependency on `Owner-Name-1.2.3` is on that version or a later one that's compatible with
//! it, as [`compatible`] defines it.

mod check;
mod model;
mod plan;
#[cfg(test)]
mod tests;

pub use check::{check_dependencies, check_listings, updates};
pub use model::*;
pub use plan::plan;

use manderrow_types::mods::ModId;
use packed_semver::Version;

/// Whether a version of a mod will do for one that depends on its version `required`: it's
/// `required` or later, and of the same major version, as Semantic Versioning has it for
/// `^required`. Before 1.0.0, the minor version is the one that mustn't change, and before 0.1.0,
/// only the same version will do.
pub fn compatible(required: Version, version: Version) -> bool {
    if version < required {
        return false;
    }
    let (required_major, required_minor, _) = required.components();
    let (major, minor, _) = version.components();
    if required_major != 0 {
        major == required_major
    } else if required_minor != 0 {
        major == 0 && minor == required_minor
    } else {
        version == required
    }
}

/// The mods that can be installed, which a game's mod index lists.
pub trait Index {
    /// A mod's listing, or `None` if it isn't listed.
    fn package(&self, id: ModId<'_>) -> Option<Package>;

    /// A listed version of a mod, or `None` if it isn't listed.
    fn version(&self, id: ModId<'_>, version: Version) -> Option<PackageVersion>;
}

/// A mod's listing.
#[derive(Debug, Clone)]
pub struct Package {
    /// The versions listed, in any order.
    pub versions: Vec<Version>,
    pub deprecated: bool,
}

/// A listed version of a mod.
#[derive(Debug, Clone)]
pub struct PackageVersion {
    pub dependencies: Vec<Dependency>,
    /// The size of its package, in bytes.
    pub size: u64,
}
