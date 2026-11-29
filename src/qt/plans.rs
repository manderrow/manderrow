//! The `ModPlan`s that show QML what changes to a profile's mods would do before they're made,
//! which `Profile`'s `plan…` methods make, and `ModPlan.apply` makes.
//!
//! A plan never changes: choosing something different for one of its mods makes a new plan.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        include!("cxx-qt-lib/qlist.h");
        type QObjectList = crate::qt::QObjectList;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
        include!("manderrow/src/qt/call.cxxqt.h");
        type Call = crate::qt::call::Call;
    }

    /// What a change does to a mod.
    #[qenum(ModChange)]
    enum ModChangeKind {
        Install,
        Remove,
        Upgrade,
        Downgrade,
        /// Installs it again: from a file, or from the mod index in place of one.
        Reinstall,
        Enable,
        Disable,
        /// Makes it the user's own, rather than a mod installed for those that depend on it.
        Adopt,
    }

    /// Why a plan changes a mod.
    #[qenum(ModChange)]
    enum ModChangeCause {
        /// The user asked for it.
        Requested,
        /// The mods in `causeMods` depend on it.
        RequiredBy,
        /// It was installed for the mods that depend on it, and none would any more.
        Unused,
        /// The user chose to remove or disable it along with the mods in `causeMods`, which it
        /// depends on.
        Dependent,
        /// Its version changes to one that suits the versions the user asked for of the mods in
        /// `causeMods`, which it depends on. It may be older.
        CompatibleWith,
    }

    /// What a mod would be left depending on.
    #[qenum(ModDependent)]
    enum ModDependentAction {
        /// Mods that are removed, which following them removes it too.
        Remove,
        /// Mods that are disabled, which following them disables it too.
        Disable,
    }

    /// What the user chooses for a mod in a plan.
    #[qenum(ModPlan)]
    enum ModChoice {
        /// What the plan decides by itself.
        Planned,
        /// Leave it as it is, installed or not, whatever the mods that depend on it need.
        Keep,
        /// Use the version given, where the mods that depend on it need others.
        Use,
        /// Remove or disable it along with the mods it depends on that are removed or disabled.
        Follow,
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        #[qproperty(QString, owner, READ, CONSTANT)]
        #[qproperty(QString, name, READ, CONSTANT)]
        #[qproperty(ModChangeKind, kind, READ, CONSTANT)]
        /// The version installed, or empty for a mod that's being installed.
        #[qproperty(QString, from_version, READ, CONSTANT)]
        /// The version installed afterwards, or empty for a mod that's being removed.
        #[qproperty(QString, to_version, READ, CONSTANT)]
        /// Whether it's enabled, before and after.
        #[qproperty(bool, from_enabled, READ, CONSTANT)]
        #[qproperty(bool, to_enabled, READ, CONSTANT)]
        /// Whether it's the user's own afterwards, rather than a mod installed for those that
        /// depend on it.
        #[qproperty(bool, user_installed, READ, CONSTANT)]
        /// Whether it's installed from a file afterwards.
        #[qproperty(bool, local, READ, CONSTANT)]
        #[qproperty(ModChangeCause, cause, READ, CONSTANT)]
        /// The mods that its cause is about, as `Owner-Name`.
        #[qproperty(QStringList, cause_mods, READ, CONSTANT)]
        /// The size of the package to download for it, in bytes, or 0 if there's none.
        #[qproperty(f64, download_size, READ, CONSTANT)]
        /// Whether the user can choose to keep it as it is, as for a change that the user didn't
        /// ask for.
        #[qproperty(bool, can_keep, READ, CONSTANT)]
        type ModChange = super::ModChangeRust;

        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        #[qproperty(QString, owner, READ, CONSTANT)]
        #[qproperty(QString, name, READ, CONSTANT)]
        /// The mods it depends on that are removed or disabled, as `Owner-Name`.
        #[qproperty(QStringList, of, READ, CONSTANT)]
        #[qproperty(ModDependentAction, action, READ, CONSTANT)]
        type ModDependent = super::ModDependentRust;

        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        #[qproperty(QString, version, READ, CONSTANT)]
        /// Whether it's the version that the plan uses.
        #[qproperty(bool, chosen, READ, CONSTANT)]
        /// The mods that it's compatible with, as `Owner-Name`.
        #[qproperty(QStringList, suits, READ, CONSTANT)]
        /// The mods that it isn't compatible with.
        #[qproperty(QStringList, breaks, READ, CONSTANT)]
        type ModConflictOption = super::ModConflictOptionRust;

        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        #[qproperty(QString, owner, READ, CONSTANT)]
        #[qproperty(QString, name, READ, CONSTANT)]
        /// The version that the plan uses.
        #[qproperty(QString, chosen, READ, CONSTANT)]
        /// Its `ModConflictOption`s: the versions that suit some of the mods that depend on it,
        /// from the latest, with the one that the plan uses.
        #[qproperty(QObjectList, options, READ, CONSTANT)]
        type ModConflict = super::ModConflictRust;

        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        /// Its `ModChange`s, by the mods' ids.
        #[qproperty(QObjectList, changes, READ, CONSTANT)]
        /// The `ModDependent`s: the mods that would be left depending on mods that are removed
        /// or disabled.
        #[qproperty(QObjectList, dependents, READ, CONSTANT)]
        /// The `ModConflict`s: the mods that others would need incompatible versions of.
        #[qproperty(QObjectList, conflicts, READ, CONSTANT)]
        /// The `ModProblem`s of the mods afterwards, whether or not the plan causes them.
        #[qproperty(QObjectList, problems, READ, CONSTANT)]
        /// Why the requests that can't be done are left out of it.
        #[qproperty(QStringList, skipped, READ, CONSTANT)]
        /// The mods that the user chose to keep as they are, as `Owner-Name`.
        #[qproperty(QStringList, kept, READ, CONSTANT)]
        /// Whether to show the plan before it's applied: it changes or removes mods that the user
        /// didn't ask it to, or leaves mods broken that weren't.
        #[qproperty(bool, needs_confirmation, READ, CONSTANT)]
        /// The size of all of the packages to download for it, in bytes.
        #[qproperty(f64, download_size, READ, CONSTANT)]
        type ModPlan = super::ModPlanRust;

        /// Plans the changes again with a choice for one of their mods, which replaces any made
        /// for it before. `version` is the version to use, for `Use`. The call returns the new
        /// `ModPlan`.
        #[qinvokable]
        fn choose(
            self: &ModPlan,
            owner: &QString,
            name: &QString,
            choice: ModChoice,
            version: &QString,
        ) -> *mut Call;

        /// Applies the changes, as long as they're still planned the same, as they won't be once
        /// the profile's mods or the mod index have changed. The call returns null once they're
        /// applied, or else the `ModPlan` of them now, without applying anything. Its task is the
        /// changes', whose `download` is the first download.
        #[qinvokable]
        fn apply(self: &ModPlan) -> *mut Call;
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");
        #[rust_name = "new_plan_object"]
        fn make_unique() -> UniquePtr<ModPlan>;
        #[rust_name = "new_change_object"]
        fn make_unique() -> UniquePtr<ModChange>;
        #[rust_name = "new_dependent_object"]
        fn make_unique() -> UniquePtr<ModDependent>;
        #[rust_name = "new_conflict_object"]
        fn make_unique() -> UniquePtr<ModConflict>;
        #[rust_name = "new_conflict_option_object"]
        fn make_unique() -> UniquePtr<ModConflictOption>;
    }
}

use core::pin::Pin;
use std::cmp::Ordering;
use std::sync::Arc;

use anyhow::Context as _;
use cxx::UniquePtr;
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QStringList};
use manderrow_resolver::{
    Cause, Change, Choice, Conflict, Dependent, DependentAction, Plan, Source,
};
use manderrow_types::mods::{ModId, ModIdBuf};
use packed_semver::Version;
use uuid::Uuid;

use super::call::{self, Call};
use super::child::Child;
use super::mods::{new_problem, parse_version};
use super::outbox::Outbox;
use super::profiles::{refreshing_mods, Profiles};
use crate::profiles::{self, ApplyError, ChangeSet, Confirmation};
use qobject::{ModChangeCause, ModChangeKind, ModChoice, ModDependentAction};

pub use qobject::ModPlan;

/// A plan of changes to a profile's mods, with what it was planned from, which a call returns as
/// a `ModPlan`.
#[derive(Clone)]
pub struct PlanInfo {
    pub profile: Uuid,
    pub changes: ChangeSet,
    pub plan: Plan,
    pub profiles: Arc<Outbox<Profiles>>,
}

impl call::Output for PlanInfo {
    fn return_from(self, call: Pin<&mut Call>) {
        call.return_object(Some(new_plan(self)));
    }
}

/// A plan of changes, or none, as `ModPlan.apply` returns once they're applied.
impl call::Output for Option<PlanInfo> {
    fn return_from(self, call: Pin<&mut Call>) {
        call.return_object(self.map(new_plan));
    }
}

/// Plans changes to a profile's mods.
pub async fn plan(
    profile: Uuid,
    profiles: Arc<Outbox<Profiles>>,
    changes: ChangeSet,
) -> anyhow::Result<PlanInfo> {
    let plan = profiles::plan_changes(super::app(), profile, &changes).await?;
    Ok(PlanInfo {
        profile,
        changes,
        plan,
        profiles,
    })
}

/// Mods' ids as QML passes them, `Owner-Name`.
pub fn parse_ids(ids: &QStringList) -> anyhow::Result<Vec<ModIdBuf>> {
    ids.iter()
        .map(|id| {
            let id = id.to_string();
            ModId::from_str(&id)
                .map(ModIdBuf::from)
                .map_err(|e| anyhow::anyhow!("Invalid mod id {id:?}: {e}"))
        })
        .collect()
}

fn ids<'a>(ids: impl IntoIterator<Item = &'a ModIdBuf>) -> QStringList {
    ids.into_iter()
        .map(|id| QString::from(&id.to_string()))
        .collect()
}

fn version(version: Version) -> QString {
    QString::from(&version.to_string())
}

#[derive(Default)]
pub struct ModPlanRust {
    changes: super::QObjectList,
    dependents: super::QObjectList,
    conflicts: super::QObjectList,
    problems: super::QObjectList,
    skipped: QStringList,
    kept: QStringList,
    needs_confirmation: bool,
    download_size: f64,
    info: Option<PlanInfo>,
}

fn new_plan(info: PlanInfo) -> UniquePtr<ModPlan> {
    let mut object = qobject::new_plan_object();
    let plan = &info.plan;
    let changes = plan
        .changes
        .iter()
        .map(|change| Child::adopt(object.pin_mut(), new_change(change)).as_qobject())
        .collect();
    let dependents = plan
        .dependents
        .iter()
        .map(|dependent| Child::adopt(object.pin_mut(), new_dependent(dependent)).as_qobject())
        .collect();
    let conflicts = plan
        .conflicts
        .iter()
        .map(|conflict| Child::adopt(object.pin_mut(), new_conflict(conflict)).as_qobject())
        .collect();
    let problems = plan
        .problems
        .iter()
        .map(|p| Child::adopt(object.pin_mut(), new_problem(&p.problem, p.new)).as_qobject())
        .collect();
    let kept = info
        .changes
        .choices
        .iter()
        .filter(|&(_, choice)| *choice == Choice::Keep)
        .map(|(id, _)| id);
    let mut rust = object.pin_mut().rust_mut();
    rust.changes = changes;
    rust.dependents = dependents;
    rust.conflicts = conflicts;
    rust.problems = problems;
    rust.skipped = plan
        .skipped
        .iter()
        .map(|skipped| QString::from(&skipped.to_string()))
        .collect();
    rust.kept = ids(kept);
    rust.needs_confirmation = plan.needs_confirmation();
    rust.download_size = plan.changes.iter().filter_map(|c| c.download).sum::<u64>() as f64;
    rust.info = Some(info);
    drop(rust);
    object
}

impl ModPlan {
    fn info(&self) -> &PlanInfo {
        self.info.as_ref().expect("a plan is made with its info")
    }

    fn choose(
        &self,
        owner: &QString,
        name: &QString,
        choice: ModChoice,
        version: &QString,
    ) -> *mut Call {
        let mut info = self.info().clone();
        let id = ModIdBuf::new(&owner.to_string(), &name.to_string());
        let choice = match choice {
            ModChoice::Planned => Ok(None),
            ModChoice::Keep => Ok(Some(Choice::Keep)),
            ModChoice::Use => parse_version(version).map(|version| Some(Choice::Use(version))),
            ModChoice::Follow => Ok(Some(Choice::Follow)),
            // QML can pass any number
            _ => Err(anyhow::anyhow!("Invalid choice {}", choice.repr)),
        };
        call::spawn(async move {
            match choice? {
                Some(choice) => info.changes.choices.insert(id, choice),
                None => info.changes.choices.remove(&id),
            };
            plan(info.profile, info.profiles, info.changes).await
        })
    }

    fn apply(&self) -> *mut Call {
        let PlanInfo {
            profile,
            changes,
            plan,
            profiles,
        } = self.info().clone();
        call::spawn_with_task(move |task| {
            refreshing_mods(profiles.clone(), profile, async move {
                let app = super::app();
                let confirmed = Confirmation::Confirmed(&plan);
                let applied =
                    profiles::apply_changes(app, profile, &changes, confirmed, task, &|_, _| {})
                        .await;
                match applied {
                    Ok(_) => Ok(None),
                    Err(ApplyError::Changed(plan)) => Ok(Some(PlanInfo {
                        profile,
                        changes,
                        plan: *plan,
                        profiles,
                    })),
                    Err(ApplyError::Failed(e)) => Err(e.context("Unable to apply the changes")),
                }
            })
        })
    }
}

pub struct ModChangeRust {
    owner: QString,
    name: QString,
    kind: ModChangeKind,
    from_version: QString,
    to_version: QString,
    from_enabled: bool,
    to_enabled: bool,
    user_installed: bool,
    local: bool,
    cause: ModChangeCause,
    cause_mods: QStringList,
    download_size: f64,
    can_keep: bool,
}

impl Default for ModChangeRust {
    fn default() -> Self {
        Self {
            owner: QString::default(),
            name: QString::default(),
            kind: ModChangeKind::Install,
            from_version: QString::default(),
            to_version: QString::default(),
            from_enabled: false,
            to_enabled: false,
            user_installed: false,
            local: false,
            cause: ModChangeCause::Requested,
            cause_mods: QStringList::default(),
            download_size: 0.0,
            can_keep: false,
        }
    }
}

fn new_change(change: &Change) -> UniquePtr<qobject::ModChange> {
    let mut object = qobject::new_change_object();
    let mut rust = object.pin_mut().rust_mut();
    rust.owner = QString::from(change.id.owner.as_str());
    rust.name = QString::from(change.id.name.as_str());
    rust.kind = match (change.from, change.to) {
        (None, _) => ModChangeKind::Install,
        (_, None) => ModChangeKind::Remove,
        (Some(from), Some(to)) => match to.version.cmp(&from.version) {
            Ordering::Greater => ModChangeKind::Upgrade,
            Ordering::Less => ModChangeKind::Downgrade,
            // from a new file, or with nothing else changed
            _ if from.source != to.source || from == to => ModChangeKind::Reinstall,
            _ if from.enabled != to.enabled => {
                if to.enabled {
                    ModChangeKind::Enable
                } else {
                    ModChangeKind::Disable
                }
            }
            _ => ModChangeKind::Adopt,
        },
    };
    if let Some(from) = change.from {
        rust.from_version = version(from.version);
        rust.from_enabled = from.enabled;
    }
    if let Some(to) = change.to {
        rust.to_version = version(to.version);
        rust.to_enabled = to.enabled;
        rust.user_installed = to.reason == manderrow_resolver::Reason::Explicit;
        rust.local = to.source == Source::Local;
    }
    let (cause, cause_mods) = match &change.cause {
        Cause::Requested => (ModChangeCause::Requested, QStringList::default()),
        Cause::RequiredBy(by) => (ModChangeCause::RequiredBy, ids(by)),
        Cause::Unused => (ModChangeCause::Unused, QStringList::default()),
        Cause::Dependent { of } => (ModChangeCause::Dependent, ids(of)),
        Cause::CompatibleWith(with) => (ModChangeCause::CompatibleWith, ids(with)),
    };
    rust.cause = cause;
    rust.cause_mods = cause_mods;
    rust.download_size = change.download.unwrap_or(0) as f64;
    rust.can_keep = change.cause != Cause::Requested;
    drop(rust);
    object
}

pub struct ModDependentRust {
    owner: QString,
    name: QString,
    of: QStringList,
    action: ModDependentAction,
}

impl Default for ModDependentRust {
    fn default() -> Self {
        Self {
            owner: QString::default(),
            name: QString::default(),
            of: QStringList::default(),
            action: ModDependentAction::Remove,
        }
    }
}

fn new_dependent(dependent: &Dependent) -> UniquePtr<qobject::ModDependent> {
    let mut object = qobject::new_dependent_object();
    let mut rust = object.pin_mut().rust_mut();
    rust.owner = QString::from(dependent.id.owner.as_str());
    rust.name = QString::from(dependent.id.name.as_str());
    rust.of = ids(&dependent.of);
    rust.action = match dependent.action {
        DependentAction::Remove => ModDependentAction::Remove,
        DependentAction::Disable => ModDependentAction::Disable,
    };
    drop(rust);
    object
}

#[derive(Default)]
pub struct ModConflictRust {
    owner: QString,
    name: QString,
    chosen: QString,
    options: super::QObjectList,
}

#[derive(Default)]
pub struct ModConflictOptionRust {
    version: QString,
    chosen: bool,
    suits: QStringList,
    breaks: QStringList,
}

fn new_conflict(conflict: &Conflict) -> UniquePtr<qobject::ModConflict> {
    let mut object = qobject::new_conflict_object();
    let options = conflict
        .options
        .iter()
        .map(|option| {
            let mut child = qobject::new_conflict_option_object();
            let mut rust = child.pin_mut().rust_mut();
            rust.version = version(option.version);
            rust.chosen = option.version == conflict.chosen;
            rust.suits = ids(&option.suits);
            rust.breaks = ids(&option.breaks);
            drop(rust);
            Child::adopt(object.pin_mut(), child).as_qobject()
        })
        .collect();
    let mut rust = object.pin_mut().rust_mut();
    rust.owner = QString::from(conflict.id.owner.as_str());
    rust.name = QString::from(conflict.id.name.as_str());
    rust.chosen = version(conflict.chosen);
    rust.options = options;
    drop(rust);
    object
}

/// A path that QML passes, which may be a `file:` URL, as a file dialog gives.
pub fn parse_path(path: &QString) -> anyhow::Result<std::path::PathBuf> {
    let path = path.to_string();
    if path.starts_with("file:") {
        url::Url::parse(&path)
            .ok()
            .and_then(|url| url.to_file_path().ok())
            .with_context(|| format!("Invalid file URL {path:?}"))
    } else {
        Ok(path.into())
    }
}
