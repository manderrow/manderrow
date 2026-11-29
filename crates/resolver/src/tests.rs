//! Plans for small, made-up mod indexes.

use std::collections::BTreeMap;

use manderrow_types::mods::{ModId, ModIdBuf};
use packed_semver::Version;

use crate::*;

fn version(s: &str) -> Version {
    Version::from_str(s).unwrap()
}

fn id(s: &str) -> ModIdBuf {
    ModId::from_str(s).unwrap().into()
}

fn ids(ids: &[&str]) -> Vec<ModIdBuf> {
    ids.iter().map(|s| id(s)).collect()
}

fn dependency(spec: &str) -> Dependency {
    Dependency::parse(spec).unwrap()
}

/// The size of every package in a [`TestIndex`].
const SIZE: u64 = 1000;

#[derive(Default)]
struct TestIndex {
    packages: BTreeMap<ModIdBuf, TestPackage>,
}

#[derive(Default)]
struct TestPackage {
    deprecated: bool,
    versions: BTreeMap<Version, Vec<Dependency>>,
}

impl TestIndex {
    /// Lists a version of a mod, like `Owner-Name-1.2.3`, with its dependencies.
    fn with(mut self, spec: &str, dependencies: &[&str]) -> Self {
        let Dependency { id, version } = dependency(spec);
        let dependencies = dependencies.iter().map(|d| dependency(d)).collect();
        self.packages
            .entry(id)
            .or_default()
            .versions
            .insert(version, dependencies);
        self
    }

    fn deprecate(mut self, mod_id: &str) -> Self {
        self.packages.get_mut(&id(mod_id)).unwrap().deprecated = true;
        self
    }

    /// A version of a mod, like `Owner-Name-1.2.3`, installed as this index lists it.
    fn installed(&self, spec: &str, reason: Reason) -> Installed {
        let Dependency { id, version } = dependency(spec);
        let dependencies = self.packages[&id].versions[&version].clone();
        Installed {
            id,
            version,
            dependencies,
            enabled: true,
            reason,
            source: Source::Index,
        }
    }
}

impl Index for TestIndex {
    fn package(&self, id: ModId<'_>) -> Option<Package> {
        let package = self.packages.get(&id.into())?;
        Some(Package {
            versions: package.versions.keys().copied().collect(),
            deprecated: package.deprecated,
        })
    }

    fn version(&self, id: ModId<'_>, version: Version) -> Option<PackageVersion> {
        let dependencies = self.packages.get(&id.into())?.versions.get(&version)?;
        Some(PackageVersion {
            dependencies: dependencies.clone(),
            size: SIZE,
        })
    }
}

fn disabled(mut m: Installed) -> Installed {
    m.enabled = false;
    m
}

fn install(mod_id: &str, version_number: Option<&str>) -> Request {
    Request::Install {
        id: id(mod_id),
        version: version_number.map(version),
    }
}

/// What a plan changes, a line for each mod, in the order of their ids.
fn changes(plan: &Plan) -> Vec<String> {
    plan.changes
        .iter()
        .map(|change| match (change.from, change.to) {
            (None, Some(to)) => format!("+{} {}", change.id, to.version),
            (Some(from), None) => format!("-{} {}", change.id, from.version),
            (Some(from), Some(to)) => {
                let mut parts = Vec::new();
                if from.version != to.version {
                    parts.push(format!("{} -> {}", from.version, to.version));
                }
                if from.enabled != to.enabled {
                    parts.push(if to.enabled { "enabled" } else { "disabled" }.to_owned());
                }
                if from.reason != to.reason {
                    parts.push(format!("{:?}", to.reason).to_lowercase());
                }
                if from.source != to.source {
                    parts.push(format!("from {:?}", to.source).to_lowercase());
                }
                if parts.is_empty() {
                    parts.push("reinstalled".to_owned());
                }
                format!("{} {}", change.id, parts.join(", "))
            }
            (None, None) => unreachable!("a change changes something"),
        })
        .collect()
}

fn cause<'p>(plan: &'p Plan, mod_id: &str) -> &'p Cause {
    let mod_id = id(mod_id);
    &plan
        .changes
        .iter()
        .find(|change| change.id == mod_id)
        .unwrap_or_else(|| panic!("{mod_id} doesn't change"))
        .cause
}

/// The problems a plan causes.
fn new_problems(plan: &Plan) -> Vec<&Problem> {
    plan.new_problems().map(|p| &p.problem).collect()
}

fn incompatible(mod_id: &str, spec: &str, installed: &str) -> Problem {
    Problem {
        id: id(mod_id),
        kind: ProblemKind::IncompatibleDependency {
            dependency: dependency(spec),
            installed: version(installed),
        },
    }
}

#[test]
fn compatible_versions_follow_caret_ranges() {
    let compatible = |required: &str, v: &str| compatible(version(required), version(v));
    assert!(compatible("1.2.3", "1.2.3"));
    assert!(compatible("1.2.3", "1.10.0"));
    assert!(!compatible("1.2.3", "1.2.2"));
    assert!(!compatible("1.2.3", "2.0.0"));
    assert!(compatible("0.2.3", "0.2.10"));
    assert!(!compatible("0.2.3", "0.3.0"));
    assert!(compatible("0.0.3", "0.0.3"));
    assert!(!compatible("0.0.3", "0.0.4"));
}

#[test]
fn installs_dependencies_at_the_latest_compatible_version() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.1.0", &[])
        .with("A-Lib-1.2.0", &[])
        .with("A-Lib-2.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.1.0"]);
    let plan = plan(&index, &[], &[install("A-App", None)], &Choices::new());
    assert_eq!(changes(&plan), ["+A-App 1.0.0", "+A-Lib 1.2.0"]);
    assert_eq!(cause(&plan, "A-App"), &Cause::Requested);
    assert_eq!(cause(&plan, "A-Lib"), &Cause::RequiredBy(ids(&["A-App"])));
    assert!(
        plan.changes
            .iter()
            .all(|change| change.download == Some(SIZE))
    );
    let lib = plan
        .changes
        .iter()
        .find(|change| change.id == id("A-Lib"))
        .unwrap();
    assert_eq!(lib.to.unwrap().reason, Reason::Dependency);
    assert!(plan.problems.is_empty());
    assert!(!plan.needs_confirmation());
}

#[test]
fn keeps_a_later_compatible_dependency() {
    let index = TestIndex::default()
        .with("A-Lib-1.1.0", &[])
        .with("A-Lib-1.2.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.1.0"]);
    let installed = [index.installed("A-Lib-1.2.0", Reason::Explicit)];
    let plan = plan(
        &index,
        &installed,
        &[install("A-App", None)],
        &Choices::new(),
    );
    assert_eq!(changes(&plan), ["+A-App 1.0.0"]);
}

#[test]
fn updates_an_incompatible_dependency_for_every_mod_that_needs_it() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.2.0", &[])
        .with("A-Old-1.0.0", &["A-Lib-1.0.0"])
        .with("A-App-1.0.0", &["A-Lib-1.1.0"]);
    let installed = [
        index.installed("A-Old-1.0.0", Reason::Explicit),
        index.installed("A-Lib-1.0.0", Reason::Dependency),
    ];
    let plan = plan(
        &index,
        &installed,
        &[install("A-App", None)],
        &Choices::new(),
    );
    assert_eq!(changes(&plan), ["+A-App 1.0.0", "A-Lib 1.0.0 -> 1.2.0"]);
    assert_eq!(
        cause(&plan, "A-Lib"),
        &Cause::RequiredBy(ids(&["A-App", "A-Old"]))
    );
    assert!(plan.needs_confirmation());
}

#[test]
fn a_conflict_goes_to_the_latest_and_flags_the_rest() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.5.0", &[])
        .with("A-Lib-2.0.0", &[])
        .with("A-Old-1.0.0", &["A-Lib-1.0.0"])
        .with("A-New-1.0.0", &["A-Lib-2.0.0"]);
    let installed = [
        index.installed("A-Old-1.0.0", Reason::Explicit),
        index.installed("A-Lib-1.5.0", Reason::Dependency),
    ];
    let requests = [install("A-New", None)];

    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["A-Lib 1.5.0 -> 2.0.0", "+A-New 1.0.0"]);
    assert_eq!(
        new_problems(&plan),
        [&incompatible("A-Old", "A-Lib-1.0.0", "2.0.0")]
    );
    assert_eq!(
        plan.conflicts,
        [Conflict {
            id: id("A-Lib"),
            chosen: version("2.0.0"),
            options: vec![
                ConflictOption {
                    version: version("2.0.0"),
                    suits: ids(&["A-New"]),
                    breaks: ids(&["A-Old"]),
                },
                ConflictOption {
                    version: version("1.5.0"),
                    suits: ids(&["A-Old"]),
                    breaks: ids(&["A-New"]),
                },
            ],
        }]
    );
    assert!(plan.needs_confirmation());

    // choosing the version that suits the mod already installed leaves it be
    let choices = Choices::from([(id("A-Lib"), Choice::Use(version("1.5.0")))]);
    let plan = super::plan(&index, &installed, &requests, &choices);
    assert_eq!(changes(&plan), ["+A-New 1.0.0"]);
    assert_eq!(
        new_problems(&plan),
        [&incompatible("A-New", "A-Lib-2.0.0", "1.5.0")]
    );
    assert_eq!(plan.conflicts.len(), 1, "the choice can still be changed");
}

#[test]
fn installing_an_older_version_downgrades_its_dependencies() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.9.0", &[])
        .with("A-Lib-2.0.0", &[])
        .with("A-Lib-2.1.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"])
        .with("A-App-2.0.0", &["A-Lib-2.0.0"]);
    let installed = [
        index.installed("A-App-2.0.0", Reason::Explicit),
        index.installed("A-Lib-2.1.0", Reason::Dependency),
    ];
    let requests = [install("A-App", Some("1.0.0"))];

    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(
        changes(&plan),
        ["A-App 2.0.0 -> 1.0.0", "A-Lib 2.1.0 -> 1.9.0"]
    );
    assert_eq!(cause(&plan, "A-Lib"), &Cause::RequiredBy(ids(&["A-App"])));
    assert!(plan.problems.is_empty());
    assert!(plan.needs_confirmation());

    // the downgrade can be overridden, which breaks the mod
    let choices = Choices::from([(id("A-Lib"), Choice::Keep)]);
    let plan = super::plan(&index, &installed, &requests, &choices);
    assert_eq!(changes(&plan), ["A-App 2.0.0 -> 1.0.0"]);
    assert_eq!(
        new_problems(&plan),
        [&incompatible("A-App", "A-Lib-1.0.0", "2.1.0")]
    );
}

#[test]
fn installing_an_older_library_downgrades_its_dependents() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-2.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"])
        .with("A-App-2.0.0", &["A-Lib-2.0.0"]);
    let installed = [
        index.installed("A-Lib-2.0.0", Reason::Explicit),
        index.installed("A-App-2.0.0", Reason::Explicit),
    ];
    let requests = [install("A-Lib", Some("1.0.0"))];

    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(
        changes(&plan),
        ["A-App 2.0.0 -> 1.0.0", "A-Lib 2.0.0 -> 1.0.0"]
    );
    assert_eq!(
        cause(&plan, "A-App"),
        &Cause::CompatibleWith(ids(&["A-Lib"]))
    );
    assert!(plan.problems.is_empty());
    assert!(plan.needs_confirmation());

    let choices = Choices::from([(id("A-App"), Choice::Keep)]);
    let plan = super::plan(&index, &installed, &requests, &choices);
    assert_eq!(changes(&plan), ["A-Lib 2.0.0 -> 1.0.0"]);
    assert_eq!(
        new_problems(&plan),
        [&incompatible("A-App", "A-Lib-2.0.0", "1.0.0")]
    );
    assert!(
        plan.conflicts.is_empty(),
        "the version asked for isn't in conflict"
    );
}

#[test]
fn updating_a_library_updates_the_mods_that_need_the_update() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-2.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"])
        .with("A-App-1.1.0", &["A-Lib-2.0.0"]);
    let installed = [
        index.installed("A-Lib-1.0.0", Reason::Explicit),
        index.installed("A-App-1.0.0", Reason::Explicit),
    ];
    let requests = [Request::Update { id: id("A-Lib") }];
    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(
        changes(&plan),
        ["A-App 1.0.0 -> 1.1.0", "A-Lib 1.0.0 -> 2.0.0"]
    );
    assert_eq!(
        cause(&plan, "A-App"),
        &Cause::CompatibleWith(ids(&["A-Lib"]))
    );
    assert!(plan.problems.is_empty());
}

#[test]
fn never_downgrades_to_a_version_from_before_a_dependency() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-2.0.0", &[])
        .with("A-App-0.1.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"]);
    let installed = [
        index.installed("A-Lib-1.0.0", Reason::Explicit),
        index.installed("A-App-1.0.0", Reason::Explicit),
    ];
    let requests = [Request::Update { id: id("A-Lib") }];
    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["A-Lib 1.0.0 -> 2.0.0"]);
    assert_eq!(
        new_problems(&plan),
        [&incompatible("A-App", "A-Lib-1.0.0", "2.0.0")]
    );
}

#[test]
fn updates_only_to_later_versions() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.1.0", &[]);
    let installed = [index.installed("A-Lib-1.1.0", Reason::Explicit)];
    let requests = [Request::Update { id: id("A-Lib") }];
    assert!(
        plan(&index, &installed, &requests, &Choices::new())
            .changes
            .is_empty()
    );
}

#[test]
fn removing_a_mod_lists_its_dependents_and_removes_unused_dependencies() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Helper-1.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0", "A-Helper-1.0.0"]);
    let installed = [
        index.installed("A-Lib-1.0.0", Reason::Explicit),
        index.installed("A-Helper-1.0.0", Reason::Dependency),
        index.installed("A-App-1.0.0", Reason::Explicit),
    ];
    let requests = [Request::Remove { id: id("A-Lib") }];

    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["-A-Lib 1.0.0"]);
    assert_eq!(
        plan.dependents,
        [Dependent {
            id: id("A-App"),
            of: ids(&["A-Lib"]),
            action: DependentAction::Remove,
        }]
    );
    assert_eq!(
        new_problems(&plan),
        [&Problem {
            id: id("A-App"),
            kind: ProblemKind::MissingDependency(dependency("A-Lib-1.0.0")),
        }]
    );
    assert!(plan.needs_confirmation());

    let mut choices = Choices::from([(id("A-App"), Choice::Follow)]);
    let plan = super::plan(&index, &installed, &requests, &choices);
    assert_eq!(
        changes(&plan),
        ["-A-App 1.0.0", "-A-Helper 1.0.0", "-A-Lib 1.0.0"]
    );
    assert_eq!(
        cause(&plan, "A-App"),
        &Cause::Dependent {
            of: ids(&["A-Lib"])
        }
    );
    assert_eq!(cause(&plan, "A-Helper"), &Cause::Unused);
    assert!(plan.dependents.is_empty());
    assert!(plan.problems.is_empty());

    choices.insert(id("A-Helper"), Choice::Keep);
    let plan = super::plan(&index, &installed, &requests, &choices);
    assert_eq!(changes(&plan), ["-A-App 1.0.0", "-A-Lib 1.0.0"]);
}

#[test]
fn removing_a_mod_keeps_dependencies_the_user_installed() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Util-1.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0", "A-Util-1.0.0"]);
    let installed = [
        index.installed("A-App-1.0.0", Reason::Explicit),
        index.installed("A-Lib-1.0.0", Reason::Dependency),
        index.installed("A-Util-1.0.0", Reason::Explicit),
    ];
    let requests = [Request::Remove { id: id("A-App") }];
    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["-A-App 1.0.0", "-A-Lib 1.0.0"]);
    assert_eq!(cause(&plan, "A-Lib"), &Cause::Unused);
    assert!(
        plan.needs_confirmation(),
        "unused dependencies are removed only once confirmed"
    );
}

#[test]
fn a_dependency_that_another_version_no_longer_needs_is_unused() {
    let index = TestIndex::default()
        .with("A-Old-1.0.0", &[])
        .with("A-New-1.0.0", &[])
        .with("A-Lib-1.0.0", &["A-Old-1.0.0"])
        .with("A-Lib-2.0.0", &["A-New-1.0.0"])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"])
        .with("A-App-2.0.0", &["A-Lib-2.0.0"]);
    let installed = [
        index.installed("A-App-1.0.0", Reason::Explicit),
        index.installed("A-Lib-1.0.0", Reason::Dependency),
        index.installed("A-Old-1.0.0", Reason::Dependency),
    ];
    let plan = plan(
        &index,
        &installed,
        &[install("A-App", None)],
        &Choices::new(),
    );
    assert_eq!(
        changes(&plan),
        [
            "A-App 1.0.0 -> 2.0.0",
            "A-Lib 1.0.0 -> 2.0.0",
            "+A-New 1.0.0",
            "-A-Old 1.0.0",
        ]
    );
    assert_eq!(cause(&plan, "A-Old"), &Cause::Unused);
}

#[test]
fn disabling_a_mod_lists_its_dependents_and_keeps_its_dependencies() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"]);
    let installed = [
        index.installed("A-App-1.0.0", Reason::Explicit),
        index.installed("A-Lib-1.0.0", Reason::Dependency),
    ];

    let requests = [Request::Disable { id: id("A-Lib") }];
    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["A-Lib disabled"]);
    assert_eq!(
        plan.dependents,
        [Dependent {
            id: id("A-App"),
            of: ids(&["A-Lib"]),
            action: DependentAction::Disable,
        }]
    );
    assert_eq!(
        new_problems(&plan),
        [&Problem {
            id: id("A-App"),
            kind: ProblemKind::DisabledDependency(dependency("A-Lib-1.0.0")),
        }]
    );

    let choices = Choices::from([(id("A-App"), Choice::Follow)]);
    let plan = super::plan(&index, &installed, &requests, &choices);
    assert_eq!(changes(&plan), ["A-App disabled", "A-Lib disabled"]);
    assert!(plan.problems.is_empty());

    let requests = [Request::Disable { id: id("A-App") }];
    let plan = super::plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(
        changes(&plan),
        ["A-App disabled"],
        "a disabled mod keeps its dependencies"
    );
}

#[test]
fn enabling_a_mod_enables_its_dependencies() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"]);
    let installed = [
        disabled(index.installed("A-App-1.0.0", Reason::Explicit)),
        disabled(index.installed("A-Lib-1.0.0", Reason::Dependency)),
    ];
    let requests = [Request::Enable { id: id("A-App") }];
    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["A-App enabled", "A-Lib enabled"]);
    assert_eq!(cause(&plan, "A-Lib"), &Cause::RequiredBy(ids(&["A-App"])));
}

#[test]
fn a_missing_dependency_doesnt_stop_an_installation() {
    let index = TestIndex::default().with("A-App-1.0.0", &["A-Gone-1.0.0"]);
    let plan = plan(&index, &[], &[install("A-App", None)], &Choices::new());
    assert_eq!(changes(&plan), ["+A-App 1.0.0"]);
    assert_eq!(
        new_problems(&plan),
        [&Problem {
            id: id("A-App"),
            kind: ProblemKind::MissingDependency(dependency("A-Gone-1.0.0")),
        }]
    );
    assert!(plan.needs_confirmation());
}

#[test]
fn skips_requests_for_what_isnt_listed() {
    let index = TestIndex::default().with("A-App-1.0.0", &[]);
    let requests = [install("A-Nope", None), install("A-App", Some("9.9.9"))];
    let plan = plan(&index, &[], &requests, &Choices::new());
    assert!(plan.changes.is_empty());
    assert_eq!(
        plan.skipped,
        [
            Skipped {
                id: id("A-Nope"),
                why: SkipReason::Unlisted,
            },
            Skipped {
                id: id("A-App"),
                why: SkipReason::VersionUnlisted(version("9.9.9")),
            },
        ]
    );
}

#[test]
fn local_mods_get_their_dependencies_from_the_index() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.1.0", &[])
        .with("A-Local-2.0.0", &[]);
    let request = Request::InstallLocal {
        id: id("A-Local"),
        version: version("1.0.0"),
        dependencies: vec![dependency("A-Lib-1.0.0")],
    };

    let plan = plan(&index, &[], std::slice::from_ref(&request), &Choices::new());
    assert_eq!(changes(&plan), ["+A-Lib 1.1.0", "+A-Local 1.0.0"]);
    let downloads = plan
        .changes
        .iter()
        .map(|change| change.download)
        .collect::<Vec<_>>();
    assert_eq!(downloads, [Some(SIZE), None]);

    let installed = [
        Installed {
            id: id("A-Local"),
            version: version("1.0.0"),
            dependencies: vec![dependency("A-Lib-1.0.0")],
            enabled: true,
            reason: Reason::Explicit,
            source: Source::Local,
        },
        index.installed("A-Lib-1.1.0", Reason::Dependency),
    ];
    let update = Request::Update { id: id("A-Local") };
    let plan = super::plan(&index, &installed, &[update], &Choices::new());
    assert!(
        plan.changes.is_empty(),
        "a local mod isn't updated from the index"
    );
    assert!(updates(&index, &installed).is_empty());
    assert!(check_listings(&index, &installed).is_empty());

    let plan = super::plan(&index, &installed, &[request], &Choices::new());
    assert_eq!(changes(&plan), ["A-Local reinstalled"]);
    assert_eq!(plan.changes[0].download, None);
}

#[test]
fn a_local_mods_version_isnt_changed_for_its_dependents() {
    let index = TestIndex::default()
        .with("A-Lib-2.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-2.0.0"]);
    let installed = [Installed {
        id: id("A-Lib"),
        version: version("1.0.0"),
        dependencies: Vec::new(),
        enabled: true,
        reason: Reason::Explicit,
        source: Source::Local,
    }];
    let plan = plan(
        &index,
        &installed,
        &[install("A-App", None)],
        &Choices::new(),
    );
    assert_eq!(changes(&plan), ["+A-App 1.0.0"]);
    assert_eq!(
        new_problems(&plan),
        [&incompatible("A-App", "A-Lib-2.0.0", "1.0.0")]
    );
    assert!(plan.conflicts.is_empty());
}

#[test]
fn cyclic_dependencies_are_resolved() {
    let index = TestIndex::default()
        .with("A-One-1.0.0", &["A-Two-1.0.0"])
        .with("A-Two-1.0.0", &["A-One-1.0.0"]);
    let plan = plan(&index, &[], &[install("A-One", None)], &Choices::new());
    assert_eq!(changes(&plan), ["+A-One 1.0.0", "+A-Two 1.0.0"]);

    let installed = [
        index.installed("A-One-1.0.0", Reason::Explicit),
        index.installed("A-Two-1.0.0", Reason::Dependency),
    ];
    let requests = [Request::Remove { id: id("A-One") }];
    let plan = super::plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["-A-One 1.0.0", "-A-Two 1.0.0"]);
}

#[test]
fn reports_updates_and_versions_taken_down() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.1.0", &[])
        .with("A-Yanked-1.0.0", &[])
        .with("A-Old-1.0.0", &[])
        .deprecate("A-Old");
    let installed = [
        index.installed("A-Lib-1.0.0", Reason::Explicit),
        Installed {
            version: version("1.1.0"),
            ..index.installed("A-Yanked-1.0.0", Reason::Explicit)
        },
        index.installed("A-Old-1.0.0", Reason::Explicit),
        Installed {
            id: id("A-Gone"),
            version: version("1.0.0"),
            dependencies: Vec::new(),
            enabled: true,
            reason: Reason::Explicit,
            source: Source::Index,
        },
    ];
    assert_eq!(
        updates(&index, &installed),
        [AvailableUpdate {
            id: id("A-Lib"),
            installed: version("1.0.0"),
            latest: version("1.1.0"),
        }]
    );
    assert_eq!(
        check_listings(&index, &installed),
        [
            Problem {
                id: id("A-Gone"),
                kind: ProblemKind::Unlisted {
                    version: version("1.0.0"),
                    latest: None,
                },
            },
            Problem {
                id: id("A-Old"),
                kind: ProblemKind::Deprecated,
            },
            Problem {
                id: id("A-Yanked"),
                kind: ProblemKind::Unlisted {
                    version: version("1.1.0"),
                    latest: Some(version("1.0.0")),
                },
            },
        ]
    );
}

#[test]
fn a_disabled_mod_needs_nothing() {
    let index = TestIndex::default().with("A-App-1.0.0", &["A-Gone-1.0.0"]);
    let installed = [disabled(index.installed("A-App-1.0.0", Reason::Explicit))];
    assert!(check_dependencies(&installed).is_empty());
}

#[test]
fn a_plan_decides_the_same_whatever_the_problems_that_mods_already_have() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"])
        .with("A-Other-1.0.0", &[]);
    let installed = [
        index.installed("A-App-1.0.0", Reason::Explicit),
        index.installed("A-Lib-1.0.0", Reason::Dependency),
        index.installed("A-Other-1.0.0", Reason::Explicit),
    ];
    let requests = [Request::Disable { id: id("A-Lib") }];
    let confirmed = plan(&index, &installed, &requests, &Choices::new());

    // the mod index now lists a mod that the plan doesn't change as deprecated
    let index = index.deprecate("A-Other");
    let now = plan(&index, &installed, &requests, &Choices::new());
    assert_ne!(now, confirmed);
    assert!(now.decides_as(&confirmed));

    let choices = Choices::from([(id("A-App"), Choice::Follow)]);
    let followed = plan(&index, &installed, &requests, &choices);
    assert!(!followed.decides_as(&confirmed));
}

#[test]
fn a_mod_already_disabled_leaves_no_dependents() {
    let index = TestIndex::default()
        .with("A-Lib-1.0.0", &[])
        .with("A-Lib-1.1.0", &[])
        .with("A-App-1.0.0", &["A-Lib-1.0.0"]);
    let installed = [
        index.installed("A-App-1.0.0", Reason::Explicit),
        disabled(index.installed("A-Lib-1.0.0", Reason::Explicit)),
    ];
    let requests = [Request::Update { id: id("A-Lib") }];
    let plan = plan(&index, &installed, &requests, &Choices::new());
    assert_eq!(changes(&plan), ["A-Lib 1.0.0 -> 1.1.0"]);
    assert!(plan.dependents.is_empty());
}
