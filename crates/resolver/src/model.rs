use std::collections::BTreeMap;
use std::fmt;

use manderrow_types::mods::{ModIdBuf, ModSpec, ModSpecParseError};
use packed_semver::Version;

use crate::compatible;

/// A version of a mod that another mod needs: that version, or a later one that's
/// [`compatible`] with it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dependency {
    pub id: ModIdBuf,
    pub version: Version,
}

impl Dependency {
    /// Parses a dependency as Thunderstore lists it, like `Owner-Name-1.2.3`.
    pub fn parse(spec: &str) -> Result<Self, ModSpecParseError<'_>> {
        let spec = ModSpec::from_str(spec)?;
        Ok(Self {
            id: spec.id().into(),
            version: spec.version,
        })
    }

    /// Whether a version of the mod will do.
    pub fn accepts(&self, version: Version) -> bool {
        compatible(self.version, version)
    }
}

/// Why a mod is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The user installed it.
    Explicit,
    /// It was installed for a mod that depends on it, so it can go once none does.
    Dependency,
}

/// Where a mod's package is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The mod index, which lists its versions.
    Index,
    /// A file, so its version only changes on request.
    Local,
}

/// A mod installed in a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: ModIdBuf,
    pub version: Version,
    pub dependencies: Vec<Dependency>,
    /// Whether the game loads it. A disabled mod needs nothing of the mods it depends on.
    pub enabled: bool,
    pub reason: Reason,
    pub source: Source,
}

/// What the user asks of a profile's mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Install a listed mod, or change the version installed: to `version`, or to the latest.
    /// The mod is the user's from then on, rather than a dependency.
    Install {
        id: ModIdBuf,
        version: Option<Version>,
    },
    /// Install a mod from a file, in place of any installed with its id.
    InstallLocal {
        id: ModIdBuf,
        version: Version,
        dependencies: Vec<Dependency>,
    },
    /// Update an installed mod to the latest version, if that's later than the one installed.
    Update {
        id: ModIdBuf,
    },
    Remove {
        id: ModIdBuf,
    },
    Enable {
        id: ModIdBuf,
    },
    Disable {
        id: ModIdBuf,
    },
}

/// What the user chose for a mod that a plan would otherwise decide by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Leave it as it is, installed or not, whatever the other mods need of it.
    Keep,
    /// Use this version of it where the mods that depend on it need another.
    Use(Version),
    /// Remove or disable it along with the mod it depends on that's being removed or disabled.
    Follow,
}

/// The choices made for a plan, by mod.
pub type Choices = BTreeMap<ModIdBuf, Choice>;

/// What would change in a profile's mods, and what would be wrong with them afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// The mods that would change, by id.
    pub changes: Vec<Change>,
    /// The mods that would be left depending on a mod that's removed or disabled, by id.
    pub dependents: Vec<Dependent>,
    /// The mods that the plan leaves others needing incompatible versions of, by id.
    pub conflicts: Vec<Conflict>,
    /// What would be wrong with the mods afterwards, whether or not it is already.
    pub problems: Vec<PlanProblem>,
    /// The requests that can't be done, which the plan leaves out.
    pub skipped: Vec<Skipped>,
}

impl Plan {
    /// Whether the user should see the plan before it's applied: it changes or removes a mod
    /// they didn't ask it to, or leaves a mod broken that wasn't. Installing the mods that the
    /// requested ones depend on doesn't need confirming by itself.
    pub fn needs_confirmation(&self) -> bool {
        let changes_others = self
            .changes
            .iter()
            .any(|change| change.cause != Cause::Requested && change.from.is_some());
        let breaks = self
            .new_problems()
            .any(|p| p.problem.severity() == Severity::Warning);
        changes_others || breaks
    }

    /// Whether another plan decides the same as this one, as the user would see it: it makes the
    /// same changes and skips the same requests, and leaves the same dependents, conflicts, and
    /// new problems. The problems that mods have either way don't count, as an update of the mod
    /// index can change those of their listings without changing anything the plan does.
    pub fn decides_as(&self, other: &Plan) -> bool {
        self.changes == other.changes
            && self.dependents == other.dependents
            && self.conflicts == other.conflicts
            && self.skipped == other.skipped
            && self.new_problems().eq(other.new_problems())
    }

    /// The problems that the plan causes.
    pub fn new_problems(&self) -> impl Iterator<Item = &PlanProblem> {
        self.problems.iter().filter(|p| p.new)
    }
}

/// How a mod is installed: what a [`Change`] changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub version: Version,
    pub enabled: bool,
    pub reason: Reason,
    pub source: Source,
}

impl From<&Installed> for State {
    fn from(installed: &Installed) -> Self {
        Self {
            version: installed.version,
            enabled: installed.enabled,
            reason: installed.reason,
            source: installed.source,
        }
    }
}

/// A change to one mod: installing it (`from` is `None`), removing it (`to` is `None`), or
/// changing its version, whether it's enabled, or why it's installed. A mod installed again
/// from a file changes even if neither of those does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: ModIdBuf,
    pub from: Option<State>,
    pub to: Option<State>,
    pub cause: Cause,
    /// The size of the package to download for it, in bytes, if it needs one from the mod index.
    pub download: Option<u64>,
}

/// Why a plan changes a mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// The user asked for it.
    Requested,
    /// These mods depend on it, by id.
    RequiredBy(Vec<ModIdBuf>),
    /// It was installed as a dependency, and nothing would depend on it any more.
    Unused,
    /// The user chose to remove or disable it along with these mods that it depends on.
    Dependent { of: Vec<ModIdBuf> },
    /// Its version changed to one that suits these mods it depends on, whose versions the user
    /// asked for or chose, by id. It may be older.
    CompatibleWith(Vec<ModIdBuf>),
}

/// A mod that would be left depending on mods that are removed or disabled. [`Choice::Follow`]
/// removes or disables it with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependent {
    pub id: ModIdBuf,
    /// The mods it depends on that are removed or disabled, by id.
    pub of: Vec<ModIdBuf>,
    /// What following them would do to it.
    pub action: DependentAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependentAction {
    Remove,
    Disable,
}

/// A mod that others need incompatible versions of, so that no version suits them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub id: ModIdBuf,
    /// The version the plan leaves it at.
    pub chosen: Version,
    /// The versions that suit some of the mods that depend on it, from the latest, with the one
    /// chosen. [`Choice::Use`] chooses another.
    pub options: Vec<ConflictOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictOption {
    pub version: Version,
    /// The mods it's compatible with, by id.
    pub suits: Vec<ModIdBuf>,
    /// The mods it isn't compatible with, by id.
    pub breaks: Vec<ModIdBuf>,
}

/// Something wrong with an installed mod.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    /// The mod it's wrong with.
    pub id: ModIdBuf,
    pub kind: ProblemKind,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProblemKind {
    /// It depends on a mod that isn't installed.
    MissingDependency(Dependency),
    /// It depends on a mod that's disabled.
    DisabledDependency(Dependency),
    /// It depends on a mod that's installed at a version that isn't compatible with the one it
    /// needs.
    IncompatibleDependency {
        dependency: Dependency,
        installed: Version,
    },
    /// The mod index no longer lists the version installed, or the mod at all, as when it's
    /// been taken down. `latest` is the latest version listed, which may be older.
    Unlisted {
        version: Version,
        latest: Option<Version>,
    },
    /// Its author has deprecated it.
    Deprecated,
}

impl Problem {
    pub fn severity(&self) -> Severity {
        match self.kind {
            ProblemKind::MissingDependency(_)
            | ProblemKind::DisabledDependency(_)
            | ProblemKind::IncompatibleDependency { .. }
            | ProblemKind::Unlisted { .. } => Severity::Warning,
            ProblemKind::Deprecated => Severity::Notice,
        }
    }

    /// The mod it depends on that's the trouble, if it's about one.
    pub fn dependency(&self) -> Option<&Dependency> {
        match &self.kind {
            ProblemKind::MissingDependency(dependency)
            | ProblemKind::DisabledDependency(dependency)
            | ProblemKind::IncompatibleDependency { dependency, .. } => Some(dependency),
            ProblemKind::Unlisted { .. } | ProblemKind::Deprecated => None,
        }
    }

    /// Whether this is the same trouble as another, between the same mods, though the versions
    /// involved may differ.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        self.id == other.id
            && std::mem::discriminant(&self.kind) == std::mem::discriminant(&other.kind)
            && self.dependency().map(|d| &d.id) == other.dependency().map(|d| &d.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Worth knowing, but nothing is broken.
    Notice,
    /// The mod may not work.
    Warning,
}

/// A problem the mods would have after a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanProblem {
    pub problem: Problem,
    /// Whether the plan causes it, rather than leaving it as it was.
    pub new: bool,
}

/// A request that a plan leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub id: ModIdBuf,
    pub why: SkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The mod index doesn't list the mod.
    Unlisted,
    /// The mod index doesn't list that version of the mod.
    VersionUnlisted(Version),
}

impl fmt::Display for Skipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.why {
            SkipReason::Unlisted => write!(f, "{} isn't in the mod index", self.id),
            SkipReason::VersionUnlisted(version) => {
                write!(f, "{}-{version} isn't in the mod index", self.id)
            }
        }
    }
}

/// A later version of an installed mod that the mod index lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub id: ModIdBuf,
    pub installed: Version,
    pub latest: Version,
}
