use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use manderrow_types::mods::ModIdBuf;
use packed_semver::Version;

use crate::{
    Cause, Change, Choice, Choices, Conflict, ConflictOption, Dependency, Dependent,
    DependentAction, Index, Installed, Plan, PlanProblem, ProblemKind, Reason, Request, SkipReason,
    Skipped, Source, State, check_dependencies, check_listings, compatible,
};

/// How many times a plan changes its mind about the version of one mod before leaving it be, so
/// that mods that keep needing different versions of each other can't keep it going.
const MAX_RESELECTIONS: u32 = 16;

/// Plans what to change in the mods installed in a profile to do what's requested.
///
/// - A version the user asks for, or chooses, is fixed: the plan doesn't change it.
/// - A mod that a changed mod depends on is installed at the latest version that suits every
///   mod that depends on it, preferring one that suits the fixed versions of the mods it depends
///   on, or left alone if the version installed already suits it.
/// - When no version suits them all, the plan uses one that suits the mod that needs the latest,
///   which leaves the others with an incompatible version, and the mod in conflict.
/// - A mod that depends on a fixed version that it doesn't suit is changed to a version that
///   does, if it has one, which may be older.
/// - A mod that isn't changed isn't looked at again: whatever was wrong with it stays as it was.
/// - A mod that was installed as a dependency, and that nothing depends on any more, is removed.
///
/// `choices` are what the user chose differently, for the mods that a plan without them
/// reported.
pub fn plan(
    index: &impl Index,
    installed: &[Installed],
    requests: &[Request],
    choices: &Choices,
) -> Plan {
    let mut planner = Planner::new(index, installed, choices);
    for request in requests {
        planner.request(request);
    }
    planner.apply_choices();
    planner.follow();
    planner.resolve();
    planner.remove_unused();
    planner.finish()
}

/// Why a plan changes a mod, other than for the mods that depend on it.
enum Mark {
    /// The user asked to install it as it is in the plan, so its version is fixed. With
    /// `reinstall`, it's installed again from a new file, even if it's installed as it was.
    Installed { reinstall: bool },
    /// The user asked to remove, enable, or disable it.
    Requested,
    /// Removed or disabled along with these mods that it depends on, as the user chose.
    Followed(Vec<ModIdBuf>),
    /// Removed as nothing depends on it any more.
    Unused,
}

/// What a plan has yet to see to.
enum Work {
    /// The mods that a mod depends on.
    Dependencies(ModIdBuf),
    /// The mods that depend on a mod whose version is fixed, which they may not suit.
    Dependents(ModIdBuf),
}

struct Planner<'a, I> {
    index: &'a I,
    choices: &'a Choices,
    /// The mods as they're installed.
    before: BTreeMap<ModIdBuf, Installed>,
    /// The mods as the plan would leave them.
    mods: BTreeMap<ModIdBuf, Installed>,
    marks: BTreeMap<ModIdBuf, Mark>,
    work: VecDeque<Work>,
    /// The versions listed of the mods looked up, from the latest.
    versions: BTreeMap<ModIdBuf, Option<Rc<[Version]>>>,
    reselections: BTreeMap<ModIdBuf, u32>,
    skipped: Vec<Skipped>,
}

impl<'a, I: Index> Planner<'a, I> {
    fn new(index: &'a I, installed: &[Installed], choices: &'a Choices) -> Self {
        let before = installed
            .iter()
            .map(|m| (m.id.clone(), m.clone()))
            .collect::<BTreeMap<_, _>>();
        Self {
            index,
            choices,
            mods: before.clone(),
            before,
            marks: BTreeMap::new(),
            work: VecDeque::new(),
            versions: BTreeMap::new(),
            reselections: BTreeMap::new(),
            skipped: Vec::new(),
        }
    }

    /// The versions listed of a mod, from the latest, or `None` if it isn't listed.
    fn versions(&mut self, id: &ModIdBuf) -> Option<Rc<[Version]>> {
        let index = self.index;
        self.versions
            .entry(id.clone())
            .or_insert_with(|| {
                let mut versions = index.package(id.as_id())?.versions;
                versions.sort_unstable_by(|a, b| b.cmp(a));
                versions.dedup();
                Some(versions.into())
            })
            .clone()
    }

    fn latest(&mut self, id: &ModIdBuf) -> Option<Version> {
        self.versions(id)?.first().copied()
    }

    /// Whether the user's requests or choices have something to do with a mod, other than its
    /// dependents' needs.
    fn is_users(&self, id: &ModIdBuf) -> bool {
        matches!(
            self.marks.get(id),
            Some(Mark::Installed { .. } | Mark::Requested | Mark::Followed(_))
        )
    }

    /// Whether the user's requests or choices remove a mod, which the plan then doesn't install
    /// again for the mods that depend on it.
    fn is_removed(&self, id: &ModIdBuf) -> bool {
        !self.mods.contains_key(id) && self.is_users(id)
    }

    /// Whether the user's requests or choices leave a mod disabled, which the plan then doesn't
    /// enable for the mods that depend on it.
    fn is_disabled(&self, id: &ModIdBuf) -> bool {
        self.mods.get(id).is_some_and(|m| !m.enabled) && self.is_users(id)
    }

    /// Whether a mod's version is the one the user asked for, or installed from a file.
    fn is_requested_version(&self, m: &Installed) -> bool {
        m.source == Source::Local || matches!(self.marks.get(&m.id), Some(Mark::Installed { .. }))
    }

    /// The version of a mod that the plan mustn't change: one the user asked for, chose, or
    /// installed from a file.
    fn fixed(&self, id: &ModIdBuf) -> Option<Version> {
        let m = self.mods.get(id)?;
        let fixed =
            self.is_requested_version(m) || self.choices.get(id) == Some(&Choice::Use(m.version));
        fixed.then_some(m.version)
    }

    fn is_kept(&self, id: &ModIdBuf) -> bool {
        self.choices.get(id) == Some(&Choice::Keep)
    }

    /// The versions that the enabled mods need of a mod, with the mods that need them.
    fn requirements(&self, id: &ModIdBuf) -> impl Iterator<Item = (Version, &ModIdBuf)> {
        self.mods.values().filter(|m| m.enabled).flat_map(move |m| {
            m.dependencies
                .iter()
                .filter(move |dependency| dependency.id == *id)
                .map(move |dependency| (dependency.version, &m.id))
        })
    }

    fn request(&mut self, request: &Request) {
        match request {
            Request::Install { id, version } => match self.listed(id, *version) {
                Ok((version, dependencies)) => {
                    let m = Installed {
                        id: id.clone(),
                        version,
                        dependencies,
                        enabled: self.mods.get(id).is_none_or(|m| m.enabled),
                        reason: Reason::Explicit,
                        source: Source::Index,
                    };
                    self.install(m, false);
                }
                Err(why) => self.skipped.push(Skipped {
                    id: id.clone(),
                    why,
                }),
            },
            Request::InstallLocal {
                id,
                version,
                dependencies,
            } => {
                let m = Installed {
                    id: id.clone(),
                    version: *version,
                    dependencies: dependencies.clone(),
                    enabled: self.mods.get(id).is_none_or(|m| m.enabled),
                    reason: Reason::Explicit,
                    source: Source::Local,
                };
                self.install(m, true);
            }
            Request::Update { id } => {
                let Some(m) = self
                    .mods
                    .get(id)
                    .filter(|m| m.source == Source::Index)
                    .cloned()
                else {
                    return;
                };
                let Some(latest) = self.latest(id).filter(|&latest| latest > m.version) else {
                    return;
                };
                let Some(listed) = self.index.version(id.as_id(), latest) else {
                    return;
                };
                let m = Installed {
                    version: latest,
                    dependencies: listed.dependencies,
                    ..m
                };
                self.install(m, false);
            }
            Request::Remove { id } => {
                if self.mods.remove(id).is_some() {
                    self.marks.insert(id.clone(), Mark::Requested);
                }
            }
            Request::Enable { id } => self.set_enabled(id, true),
            Request::Disable { id } => self.set_enabled(id, false),
        }
    }

    fn set_enabled(&mut self, id: &ModIdBuf, enabled: bool) {
        let Some(m) = self.mods.get_mut(id) else {
            return;
        };
        m.enabled = enabled;
        // an installation requested before it keeps its version fixed
        self.marks.entry(id.clone()).or_insert(Mark::Requested);
        if enabled {
            self.work.push_back(Work::Dependencies(id.clone()));
        }
    }

    /// A listed version of a mod, `version` or the latest, with its dependencies.
    fn listed(
        &mut self,
        id: &ModIdBuf,
        version: Option<Version>,
    ) -> Result<(Version, Vec<Dependency>), SkipReason> {
        let latest = self.latest(id).ok_or(SkipReason::Unlisted)?;
        let version = version.unwrap_or(latest);
        let listed = self
            .index
            .version(id.as_id(), version)
            .ok_or(SkipReason::VersionUnlisted(version))?;
        Ok((version, listed.dependencies))
    }

    /// Installs a mod as the user asked, at a version that's then fixed.
    fn install(&mut self, m: Installed, reinstall: bool) {
        let id = m.id.clone();
        self.marks.insert(id.clone(), Mark::Installed { reinstall });
        self.work.push_back(Work::Dependencies(id.clone()));
        self.work.push_back(Work::Dependents(id.clone()));
        self.mods.insert(id, m);
    }

    /// Changes the installed mods whose versions the user chose to those versions. The mods to
    /// be installed get theirs as they're selected.
    fn apply_choices(&mut self) {
        let choices = self.choices;
        for (id, choice) in choices {
            let Choice::Use(version) = *choice else {
                continue;
            };
            let Some(m) = self.mods.get(id).filter(|m| !self.is_requested_version(m)) else {
                continue;
            };
            if m.version != version {
                let Some(listed) = self.index.version(id.as_id(), version) else {
                    continue;
                };
                self.set_version(id, version, listed.dependencies);
            }
            self.work.push_back(Work::Dependents(id.clone()));
        }
    }

    fn set_version(&mut self, id: &ModIdBuf, version: Version, dependencies: Vec<Dependency>) {
        if let Some(m) = self.mods.get_mut(id) {
            m.version = version;
            m.dependencies = dependencies;
            self.work.push_back(Work::Dependencies(id.clone()));
        }
    }

    /// The mods that the user's requests or choices remove or disable that a mod depends on, if
    /// there are any, and what removing or disabling it along with them would do. Those that were
    /// already disabled don't count.
    fn left_depending(&self, m: &Installed) -> Option<(Vec<ModIdBuf>, DependentAction)> {
        let depended_on = |is: fn(&Self, &ModIdBuf) -> bool| {
            sorted_ids(
                m.dependencies
                    .iter()
                    .map(|dependency| &dependency.id)
                    .filter(|id| is(self, id)),
            )
        };
        let removed = depended_on(Self::is_removed);
        if !removed.is_empty() {
            return Some((removed, DependentAction::Remove));
        }
        // a disabled mod needs nothing of the mods it depends on
        if !m.enabled {
            return None;
        }
        let disabled = depended_on(Self::is_newly_disabled);
        (!disabled.is_empty()).then_some((disabled, DependentAction::Disable))
    }

    /// Whether the user's requests or choices disable a mod that was enabled.
    fn is_newly_disabled(&self, id: &ModIdBuf) -> bool {
        self.is_disabled(id) && self.before.get(id).is_some_and(|m| m.enabled)
    }

    /// Removes or disables the mods that the user chose to have follow the mods they depend on,
    /// which may leave more of them to.
    fn follow(&mut self) {
        while let Some((id, of, action)) = self.next_to_follow() {
            match action {
                DependentAction::Remove => {
                    self.mods.remove(&id);
                }
                DependentAction::Disable => {
                    if let Some(m) = self.mods.get_mut(&id) {
                        m.enabled = false;
                    }
                }
            }
            self.marks.insert(id, Mark::Followed(of));
        }
    }

    fn next_to_follow(&self) -> Option<(ModIdBuf, Vec<ModIdBuf>, DependentAction)> {
        self.choices
            .iter()
            // the mods that the requests are about do as they ask
            .filter(|&(id, choice)| *choice == Choice::Follow && !self.marks.contains_key(id))
            .find_map(|(id, _)| {
                let (of, action) = self.left_depending(self.mods.get(id)?)?;
                Some((id.clone(), of, action))
            })
    }

    fn resolve(&mut self) {
        while let Some(work) = self.work.pop_front() {
            match work {
                Work::Dependencies(id) => {
                    let Some(m) = self.mods.get(&id).filter(|m| m.enabled) else {
                        continue;
                    };
                    for dependency in m.dependencies.clone() {
                        self.require(&dependency);
                    }
                }
                Work::Dependents(id) => {
                    let Some(version) = self.fixed(&id) else {
                        continue;
                    };
                    let unsuited = self
                        .mods
                        .values()
                        .filter(|m| {
                            m.enabled
                                && m.dependencies.iter().any(|dependency| {
                                    dependency.id == id && !dependency.accepts(version)
                                })
                        })
                        .map(|m| m.id.clone())
                        .collect::<Vec<_>>();
                    for dependent in unsuited {
                        self.reselect(&dependent);
                    }
                }
            }
        }
    }

    /// Sees to a mod that an enabled mod depends on: installs it, enables it, or changes its
    /// version, unless it will do as it is, or isn't the plan's to change.
    fn require(&mut self, dependency: &Dependency) {
        let id = &dependency.id;
        if self.is_removed(id) || self.is_disabled(id) || self.is_kept(id) {
            return;
        }
        let Some(m) = self.mods.get_mut(id) else {
            let Some((version, dependencies)) = self.select(id) else {
                return;
            };
            let m = Installed {
                id: id.clone(),
                version,
                dependencies,
                enabled: true,
                reason: Reason::Dependency,
                source: Source::Index,
            };
            self.mods.insert(id.clone(), m);
            self.work.push_back(Work::Dependencies(id.clone()));
            return;
        };
        let was_enabled = std::mem::replace(&mut m.enabled, true);
        let accepted = dependency.accepts(m.version);
        // reselecting it sees to its dependencies
        let reselected = !accepted && self.reselect(id);
        if !was_enabled && !reselected {
            self.work.push_back(Work::Dependencies(id.clone()));
        }
    }

    /// Changes the version of an installed mod to the one [`Self::select`] selects, unless its
    /// version isn't the plan's to change. Returns whether it changed.
    fn reselect(&mut self, id: &ModIdBuf) -> bool {
        if self.fixed(id).is_some() || self.is_kept(id) {
            return false;
        }
        if self
            .reselections
            .get(id)
            .is_some_and(|&n| n >= MAX_RESELECTIONS)
        {
            return false;
        }
        let Some(current) = self.mods.get(id).map(|m| m.version) else {
            return false;
        };
        let Some((version, dependencies)) = self.select(id).filter(|&(v, _)| v != current) else {
            return false;
        };
        *self.reselections.entry(id.clone()).or_default() += 1;
        self.set_version(id, version, dependencies);
        true
    }

    /// The version of a mod to use, with its dependencies, or `None` if it isn't listed: the
    /// version the user chose, or the latest that suits every enabled mod that depends on it,
    /// preferring one that suits the fixed versions of the mods it depends on. When none suits
    /// them all, it's one that suits the mod that needs the latest, preferring the one installed.
    fn select(&mut self, id: &ModIdBuf) -> Option<(Version, Vec<Dependency>)> {
        let versions = self.versions(id)?;
        if let Some(&Choice::Use(version)) = self.choices.get(id)
            && let Some(listed) = self.index.version(id.as_id(), version)
        {
            return Some((version, listed.dependencies));
        }
        let required = self
            .requirements(id)
            .map(|(version, _)| version)
            .collect::<Vec<_>>();
        let suits_all = |version: Version| required.iter().all(|&r| compatible(r, version));

        let mut suits_dependents = None;
        for &version in versions.iter().filter(|&&version| suits_all(version)) {
            let Some(listed) = self.index.version(id.as_id(), version) else {
                continue;
            };
            if self.suits_fixed(id, &listed.dependencies) {
                return Some((version, listed.dependencies));
            }
            suits_dependents.get_or_insert((version, listed.dependencies));
        }
        if suits_dependents.is_some() {
            return suits_dependents;
        }

        let highest = required.iter().copied().max()?;
        let current = self.mods.get(id);
        let version = current
            .map(|m| m.version)
            .filter(|&version| compatible(highest, version))
            .or_else(|| versions.iter().copied().find(|&v| compatible(highest, v)))
            .or(current.map(|m| m.version))
            .or(versions.first().copied())?;
        let dependencies = match self.index.version(id.as_id(), version) {
            Some(listed) => listed.dependencies,
            // the version installed, which is no longer listed
            None => current?.dependencies.clone(),
        };
        Some((version, dependencies))
    }

    /// Whether a version of a mod with `dependencies` suits the fixed versions of the mods it
    /// depends on, and still depends on those that the version installed does. Without the
    /// latter, an old version from before it depended on them would do.
    fn suits_fixed(&self, id: &ModIdBuf, dependencies: &[Dependency]) -> bool {
        let suits = dependencies.iter().all(|dependency| {
            self.fixed(&dependency.id)
                .is_none_or(|v| dependency.accepts(v))
        });
        let keeps = self.mods.get(id).is_none_or(|m| {
            m.dependencies
                .iter()
                .filter(|old| self.fixed(&old.id).is_some())
                .all(|old| dependencies.iter().any(|new| new.id == old.id))
        });
        suits && keeps
    }

    /// Removes the mods installed as dependencies that nothing depends on any more, and drops
    /// those the plan was going to install that nothing needs after all.
    fn remove_unused(&mut self) {
        let unused = {
            let explicit_before = self
                .before
                .values()
                .filter(|m| m.reason == Reason::Explicit)
                .map(|m| &m.id);
            let used_before = reachable(&self.before, explicit_before);
            // The mods to keep whatever depends on them: the user's own, those the requests and
            // choices are about, and those that nothing depended on already, which the user
            // chose to keep when that came to be.
            let roots = self
                .mods
                .values()
                .filter(|m| {
                    m.reason == Reason::Explicit
                        || self.marks.contains_key(&m.id)
                        || self.is_kept(&m.id)
                        || (self.before.contains_key(&m.id) && !used_before.contains(&m.id))
                })
                .map(|m| &m.id);
            let used = reachable(&self.mods, roots);
            self.mods
                .keys()
                .filter(|id| !used.contains(id))
                .cloned()
                .collect::<Vec<_>>()
        };
        for id in unused {
            self.mods.remove(&id);
            if self.before.contains_key(&id) {
                self.marks.insert(id, Mark::Unused);
            }
        }
    }

    fn finish(mut self) -> Plan {
        let changes = self.changes();
        let dependents = self.dependents();
        let problems = self.problems();
        let conflicts = self.conflicts(&problems);
        Plan {
            changes,
            dependents,
            conflicts,
            problems,
            skipped: self.skipped,
        }
    }

    fn changes(&self) -> Vec<Change> {
        let ids = self
            .before
            .keys()
            .chain(self.mods.keys())
            .collect::<BTreeSet<_>>();
        ids.into_iter()
            .filter_map(|id| {
                let from = self.before.get(id).map(State::from);
                let to = self.mods.get(id).map(State::from);
                let mark = self.marks.get(id);
                let reinstall = matches!(mark, Some(Mark::Installed { reinstall: true }));
                if from == to && !reinstall {
                    return None;
                }
                let cause = match mark {
                    Some(Mark::Installed { .. } | Mark::Requested) => Cause::Requested,
                    Some(Mark::Followed(of)) => Cause::Dependent { of: of.clone() },
                    Some(Mark::Unused) => Cause::Unused,
                    None => match self.made_compatible_with(id) {
                        with if with.is_empty() => Cause::RequiredBy(self.required_by(id)),
                        with => Cause::CompatibleWith(with),
                    },
                };
                let download = to
                    .filter(|to| {
                        to.source == Source::Index
                            && from.is_none_or(|from| {
                                from.source == Source::Local || from.version != to.version
                            })
                    })
                    .and_then(|to| self.index.version(id.as_id(), to.version))
                    .map(|listed| listed.size);
                Some(Change {
                    id: id.clone(),
                    from,
                    to,
                    cause,
                    download,
                })
            })
            .collect()
    }

    /// The enabled mods that depend on a mod and that its version suits, by id, or all of those
    /// that depend on it if it suits none.
    fn required_by(&self, id: &ModIdBuf) -> Vec<ModIdBuf> {
        let Some(version) = self.mods.get(id).map(|m| m.version) else {
            return Vec::new();
        };
        let suited = sorted_ids(
            self.requirements(id)
                .filter(|&(required, _)| compatible(required, version))
                .map(|(_, by)| by),
        );
        if suited.is_empty() {
            sorted_ids(self.requirements(id).map(|(_, by)| by))
        } else {
            suited
        }
    }

    /// The mods with fixed versions that a mod's new version suits and its old one didn't, by
    /// id: what its version changed for.
    fn made_compatible_with(&self, id: &ModIdBuf) -> Vec<ModIdBuf> {
        let (Some(before), Some(after)) = (self.before.get(id), self.mods.get(id)) else {
            return Vec::new();
        };
        if before.version == after.version {
            return Vec::new();
        }
        sorted_ids(
            after
                .dependencies
                .iter()
                .filter(|new| {
                    self.fixed(&new.id).is_some_and(|fixed| {
                        new.accepts(fixed)
                            && before
                                .dependencies
                                .iter()
                                .any(|old| old.id == new.id && !old.accepts(fixed))
                    })
                })
                .map(|dependency| &dependency.id),
        )
    }

    fn dependents(&self) -> Vec<Dependent> {
        self.mods
            .values()
            .filter_map(|m| {
                let (of, action) = self.left_depending(m)?;
                Some(Dependent {
                    id: m.id.clone(),
                    of,
                    action,
                })
            })
            .collect()
    }

    fn problems(&self) -> Vec<PlanProblem> {
        let check = |mods: &BTreeMap<ModIdBuf, Installed>| {
            let mut problems = check_dependencies(mods.values());
            problems.extend(check_listings(self.index, mods.values()));
            problems.sort();
            problems
        };
        let was = check(&self.before);
        check(&self.mods)
            .into_iter()
            .map(|problem| PlanProblem {
                new: !was.iter().any(|was| was.same_as(&problem)),
                problem,
            })
            .collect()
    }

    /// The mods that the plan leaves others needing incompatible versions of, other than those
    /// whose versions the user asked for, which the user decides by asking for another.
    fn conflicts(&mut self, problems: &[PlanProblem]) -> Vec<Conflict> {
        let ids = problems
            .iter()
            .filter(|p| p.new)
            .filter_map(|p| match &p.problem.kind {
                ProblemKind::IncompatibleDependency { dependency, .. } => Some(&dependency.id),
                _ => None,
            })
            .filter(|id| {
                self.mods
                    .get(*id)
                    .is_some_and(|m| !self.is_requested_version(m))
            })
            .cloned()
            .collect::<BTreeSet<_>>();
        ids.iter().filter_map(|id| self.conflict(id)).collect()
    }

    /// The latest versions of a mod that suit each of the mods that depend on it, with the one
    /// chosen, and which mods each suits.
    fn conflict(&mut self, id: &ModIdBuf) -> Option<Conflict> {
        let versions = self.versions(id).unwrap_or_default();
        let chosen = self.mods.get(id)?.version;
        let requirements = self.requirements(id).collect::<Vec<_>>();
        let mut candidates = requirements
            .iter()
            .filter_map(|&(required, _)| {
                versions.iter().copied().find(|&v| compatible(required, v))
            })
            .chain([chosen])
            .collect::<Vec<_>>();
        candidates.sort_unstable_by(|a, b| b.cmp(a));
        candidates.dedup();
        let options = candidates
            .into_iter()
            .map(|version| {
                let (suits, breaks): (Vec<_>, Vec<_>) = requirements
                    .iter()
                    .partition(|&&(required, _)| compatible(required, version));
                ConflictOption {
                    version,
                    suits: sorted_ids(suits.into_iter().map(|&(_, by)| by)),
                    breaks: sorted_ids(breaks.into_iter().map(|&(_, by)| by)),
                }
            })
            .collect();
        Some(Conflict {
            id: id.clone(),
            chosen,
            options,
        })
    }
}

/// The mods that `roots` depend on, directly or through others, with `roots`.
fn reachable<'m>(
    mods: &'m BTreeMap<ModIdBuf, Installed>,
    roots: impl IntoIterator<Item = &'m ModIdBuf>,
) -> BTreeSet<&'m ModIdBuf> {
    let mut reached = BTreeSet::new();
    let mut stack = roots.into_iter().collect::<Vec<_>>();
    while let Some(id) = stack.pop() {
        let Some((id, m)) = mods.get_key_value(id) else {
            continue;
        };
        if reached.insert(id) {
            stack.extend(m.dependencies.iter().map(|dependency| &dependency.id));
        }
    }
    reached
}

/// Ids in order, without repeats.
fn sorted_ids<'i>(ids: impl IntoIterator<Item = &'i ModIdBuf>) -> Vec<ModIdBuf> {
    let mut ids = ids.into_iter().collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter().cloned().collect()
}
