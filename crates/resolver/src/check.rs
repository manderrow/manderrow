//! What's wrong with the mods installed in a profile, and which of them have updates.

use std::collections::BTreeMap;

use manderrow_types::mods::ModIdBuf;

use crate::{AvailableUpdate, Index, Installed, Problem, ProblemKind, Source};

/// The enabled mods whose dependencies aren't installed, are disabled, or are installed at
/// versions that aren't compatible with the ones they need, in order. It needs no mod index.
pub fn check_dependencies<'a>(mods: impl IntoIterator<Item = &'a Installed>) -> Vec<Problem> {
    let mods = mods
        .into_iter()
        .map(|m| (&m.id, m))
        .collect::<BTreeMap<&ModIdBuf, &Installed>>();
    let mut problems = Vec::new();
    for m in mods.values().filter(|m| m.enabled) {
        for dependency in &m.dependencies {
            let kind = match mods.get(&dependency.id) {
                None => ProblemKind::MissingDependency(dependency.clone()),
                Some(on) if !on.enabled => ProblemKind::DisabledDependency(dependency.clone()),
                Some(on) if !dependency.accepts(on.version) => {
                    ProblemKind::IncompatibleDependency {
                        dependency: dependency.clone(),
                        installed: on.version,
                    }
                }
                Some(_) => continue,
            };
            problems.push(Problem {
                id: m.id.clone(),
                kind,
            });
        }
    }
    problems.sort();
    problems
}

/// The mods from the mod index that it no longer lists as they're installed, or lists as
/// deprecated, in order. `index` must be the fetched index of the mods' game: every mod is
/// unlisted in one that hasn't been fetched.
pub fn check_listings<'a>(
    index: &impl Index,
    mods: impl IntoIterator<Item = &'a Installed>,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    for m in mods.into_iter().filter(|m| m.source == Source::Index) {
        let package = index.package(m.id.as_id());
        let listed = package
            .as_ref()
            .is_some_and(|package| package.versions.contains(&m.version));
        if !listed {
            problems.push(Problem {
                id: m.id.clone(),
                kind: ProblemKind::Unlisted {
                    version: m.version,
                    latest: package
                        .as_ref()
                        .and_then(|p| p.versions.iter().copied().max()),
                },
            });
        }
        if package.is_some_and(|package| package.deprecated) {
            problems.push(Problem {
                id: m.id.clone(),
                kind: ProblemKind::Deprecated,
            });
        }
    }
    problems.sort();
    problems
}

/// The mods from the mod index whose latest listed version is later than the one installed, by
/// id. A mod whose latest version is older isn't one: [`check_listings`] reports it.
pub fn updates<'a>(
    index: &impl Index,
    mods: impl IntoIterator<Item = &'a Installed>,
) -> Vec<AvailableUpdate> {
    let mut updates = mods
        .into_iter()
        .filter(|m| m.source == Source::Index)
        .filter_map(|m| {
            let latest = index.package(m.id.as_id())?.versions.into_iter().max()?;
            (latest > m.version).then(|| AvailableUpdate {
                id: m.id.clone(),
                installed: m.version,
                latest,
            })
        })
        .collect::<Vec<_>>();
    updates.sort_by(|a, b| a.id.cmp(&b.id));
    updates
}
