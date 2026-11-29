//! The `Mod`s and `ModVersion`s that QML is given: listings and summaries from the mod index, and
//! the mods installed in profiles.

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
        include!("cxx-qt-lib/qdatetime.h");
        type QDateTime = cxx_qt_lib::QDateTime;
        include!("manderrow/src/qt/call.cxxqt.h");
        type Call = crate::qt::call::Call;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        #[qproperty(QString, version_number, READ, CONSTANT)]
        #[qproperty(QString, description, READ, CONSTANT)]
        /// The versions it depends on, as `Owner-Name-1.2.3`.
        #[qproperty(QStringList, dependencies, READ, CONSTANT)]
        #[qproperty(f64, downloads, READ, CONSTANT)]
        #[qproperty(QDateTime, date_created, READ, CONSTANT)]
        #[qproperty(QString, website_url, READ, CONSTANT)]
        #[qproperty(bool, is_active, READ, CONSTANT)]
        /// The size of its package, in bytes.
        #[qproperty(f64, file_size, READ, CONSTANT)]
        type ModVersion = super::ModVersionRust;

        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        #[qproperty(QString, owner, READ, CONSTANT)]
        #[qproperty(QString, name, READ, CONSTANT)]
        #[qproperty(QString, donation_link, READ, NOTIFY = changed)]
        #[qproperty(QDateTime, date_created, READ, NOTIFY = changed)]
        #[qproperty(bool, is_deprecated, READ, NOTIFY = changed)]
        #[qproperty(bool, has_nsfw_content, READ, NOTIFY = changed)]
        #[qproperty(QStringList, categories, READ, NOTIFY = changed)]
        /// Its `ModVersion`s, from the latest: all of them for a listing, or the latest for a
        /// summary, as a list of mods shows.
        #[qproperty(QObjectList, versions, READ, NOTIFY = changed)]
        /// The downloads of all of its versions, for a summary.
        #[qproperty(f64, total_downloads, READ, NOTIFY = changed)]
        /// The version installed, for a mod installed in a profile, or null.
        #[qproperty(*mut ModVersion, version, READ, NOTIFY = changed)]
        /// The version it's shown with: the version installed, or the latest.
        #[qproperty(*mut ModVersion, display_version, READ, NOTIFY = changed)]
        /// Whether the game loads it, which it doesn't once it's disabled.
        #[qproperty(bool, enabled, READ, NOTIFY = changed)]
        /// Whether the user installed it, rather than as a mod that another depends on, which
        /// is offered for removal once none does.
        #[qproperty(bool, user_installed, READ, NOTIFY = changed)]
        /// Whether it's installed from a file, rather than from the mod index.
        #[qproperty(bool, local, READ, NOTIFY = changed)]
        /// The `ModProblem`s of the mods that it depends on, for a mod installed in a profile:
        /// those that aren't installed, are disabled, or are of versions it isn't compatible
        /// with, which may keep it from working.
        #[qproperty(QObjectList, problems, READ, NOTIFY = changed)]
        type Mod = super::ModRust;

        #[qsignal]
        fn changed(self: Pin<&mut Mod>);

        /// Fetches the README of one of its versions. The call returns its Markdown, which is
        /// empty if it has none.
        #[qinvokable]
        fn readme(self: &Mod, version: &QString) -> *mut Call;

        /// Fetches the changelog of one of its versions, as `readme` does its README.
        #[qinvokable]
        fn changelog(self: &Mod, version: &QString) -> *mut Call;

        #[qobject]
        #[qml_element]
        #[qml_uncreatable]
        /// The mod it's wrong with.
        #[qproperty(QString, owner, READ, CONSTANT)]
        #[qproperty(QString, name, READ, CONSTANT)]
        #[qproperty(ModProblemKind, kind, READ, CONSTANT)]
        #[qproperty(ModProblemSeverity, severity, READ, CONSTANT)]
        /// The mod it depends on that's the trouble, as `Owner-Name`, or empty if it's not about
        /// one.
        #[qproperty(QString, dependency, READ, CONSTANT)]
        /// The version of the mod it depends on that it needs, or a later one that's compatible
        /// with it.
        #[qproperty(QString, required_version, READ, CONSTANT)]
        /// The version installed: of the mod it depends on, for an incompatible one, or of the mod
        /// itself, for one that's unlisted.
        #[qproperty(QString, installed_version, READ, CONSTANT)]
        /// The latest version that the mod index lists, for an unlisted version, which may be
        /// older than the one installed, or empty.
        #[qproperty(QString, latest_version, READ, CONSTANT)]
        /// Whether a plan would cause it, rather than leave it as it was. It's false outside of
        /// a plan.
        #[qproperty(bool, is_new, READ, CONSTANT)]
        type ModProblem = super::ModProblemRust;
    }

    /// What's wrong with a mod.
    #[qenum(ModProblem)]
    enum ModProblemKind {
        /// It depends on a mod that isn't installed.
        MissingDependency,
        /// It depends on a mod that's disabled.
        DisabledDependency,
        /// It depends on a mod that's installed at a version it isn't compatible with.
        IncompatibleDependency,
        /// The mod index no longer lists the version installed, or the mod at all, as when it's
        /// been taken down.
        Unlisted,
        /// Its author has deprecated it.
        Deprecated,
    }

    #[qenum(ModProblem)]
    enum ModProblemSeverity {
        /// Worth knowing, but nothing is broken.
        Notice,
        /// The mod may not work.
        Warning,
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");
        #[rust_name = "new_mod_object"]
        fn make_unique() -> UniquePtr<Mod>;
        #[rust_name = "new_version_object"]
        fn make_unique() -> UniquePtr<ModVersion>;
        #[rust_name = "new_problem_object"]
        fn make_unique() -> UniquePtr<ModProblem>;
    }
}

use core::pin::Pin;

use anyhow::anyhow;
use cxx::UniquePtr;
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QDateTime, QString, QStringList, QTimeZone};
use manderrow_resolver::{Problem, ProblemKind, Reason, Severity, Source};
use manderrow_types::mods::{ArchivedModRef, ArchivedModVersionRef, ModId, Timestamp};
use packed_semver::Version;

use super::call::{self, Call};
use super::child::Child;
use super::QObjectList;
use crate::mod_index::thunderstore::{self, ModMarkdown};
use crate::profiles::{ManifestVersion, ProfileMod};
use crate::Reqwest;

pub use qobject::{Mod, ModProblem, ModVersion};
use qobject::{ModProblemKind, ModProblemSeverity};

/// A mod, by its owner and name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModKey {
    pub owner: String,
    pub name: String,
}

impl ModKey {
    pub fn of(owner: &QString, name: &QString) -> Self {
        Self {
            owner: owner.to_string(),
            name: name.to_string(),
        }
    }

    /// The mod's id in the mod index.
    pub fn id(&self) -> ModId<'_> {
        ModId {
            owner: self.owner.as_str().into(),
            name: self.name.as_str().into(),
        }
    }
}

/// A version of a mod, as QML passes it.
pub fn parse_version(version: &QString) -> anyhow::Result<Version> {
    let version = version.to_string();
    Version::from_str(&version).map_err(|e| anyhow!("Invalid version {version:?}: {e}"))
}

/// What a `Mod` shows, which the backend sends the Qt thread to make one of.
pub struct ModInfo {
    pub owner: String,
    pub name: String,
    pub donation_link: Option<String>,
    pub date_created: Timestamp,
    pub is_deprecated: bool,
    pub has_nsfw_content: bool,
    pub categories: Vec<String>,
    pub versions: Vec<VersionInfo>,
    pub total_downloads: u64,
    pub version: Option<VersionInfo>,
    /// How it's installed, for a mod installed in a profile.
    pub installation: Option<Installation>,
}

/// How a mod is installed in a profile.
pub struct Installation {
    pub enabled: bool,
    pub reason: Reason,
    pub source: Source,
    /// What's wrong with the mods it depends on.
    pub problems: Vec<Problem>,
}

/// What a `ModVersion` shows.
pub struct VersionInfo {
    pub version_number: Version,
    pub description: String,
    pub dependencies: Vec<String>,
    pub downloads: u64,
    pub date_created: Timestamp,
    pub website_url: Option<String>,
    pub is_active: bool,
    pub file_size: u64,
}

impl ModInfo {
    /// A mod in the mod index, with all of its versions.
    pub fn listing(m: &ArchivedModRef) -> Self {
        Self::from_index(m, m.versions.iter().map(VersionInfo::from_index).collect())
    }

    /// A mod in the mod index as a list shows it, with only its latest version, and the
    /// downloads of all of them. Most of a mod's size is in its older versions.
    pub fn summary(m: &ArchivedModRef) -> Self {
        Self::from_index(
            m,
            m.versions
                .first()
                .map(VersionInfo::from_index)
                .into_iter()
                .collect(),
        )
    }

    fn from_index(m: &ArchivedModRef, versions: Vec<VersionInfo>) -> Self {
        Self {
            owner: m.owner.to_string(),
            name: m.name.to_string(),
            donation_link: m.donation_link.as_ref().map(|link| link.to_string()),
            date_created: m.date_created.into(),
            is_deprecated: m.is_deprecated,
            has_nsfw_content: m.has_nsfw_content,
            categories: m
                .categories
                .iter()
                .map(|category| category.to_string())
                .collect(),
            versions,
            total_downloads: m.versions.iter().map(|v| v.downloads.to_native()).sum(),
            version: None,
            installation: None,
        }
    }

    /// A mod installed in a profile, with what's wrong with the mods it depends on.
    pub fn installed(m: ProfileMod, problems: Vec<Problem>) -> Self {
        let ProfileMod { manifest, enabled } = m;
        let installation = Installation {
            enabled,
            reason: manifest.reason,
            source: manifest.source,
            problems,
        };
        let version = VersionInfo::from_manifest(manifest.version);
        Self {
            owner: manifest.owner,
            name: manifest.name,
            donation_link: manifest.donation_link,
            date_created: manifest.date_created,
            is_deprecated: manifest.is_deprecated,
            has_nsfw_content: manifest.has_nsfw_content,
            categories: manifest.categories,
            versions: Vec::new(),
            total_downloads: version.downloads,
            version: Some(version),
            installation: Some(installation),
        }
    }
}

impl VersionInfo {
    fn from_index(v: &ArchivedModVersionRef) -> Self {
        Self {
            version_number: v.version_number.get(),
            description: v.description.to_string(),
            dependencies: v.dependencies.iter().map(|d| d.to_string()).collect(),
            downloads: v.downloads.to_native(),
            date_created: v.date_created.into(),
            website_url: v.website_url.as_ref().map(|url| url.to_string()),
            is_active: v.is_active,
            file_size: v.file_size.to_native(),
        }
    }

    fn from_manifest(v: ManifestVersion) -> Self {
        Self {
            version_number: v.version_number,
            description: v.description,
            dependencies: v.dependencies,
            downloads: v.downloads,
            date_created: v.date_created,
            website_url: v.website_url,
            is_active: v.is_active,
            file_size: v.file_size,
        }
    }
}

#[derive(Default)]
pub struct ModVersionRust {
    version_number: QString,
    description: QString,
    dependencies: QStringList,
    downloads: f64,
    date_created: QDateTime,
    website_url: QString,
    is_active: bool,
    file_size: f64,
}

pub struct ModRust {
    owner: QString,
    name: QString,
    donation_link: QString,
    date_created: QDateTime,
    is_deprecated: bool,
    has_nsfw_content: bool,
    categories: QStringList,
    versions: QObjectList,
    total_downloads: f64,
    version: *mut ModVersion,
    display_version: *mut ModVersion,
    enabled: bool,
    user_installed: bool,
    local: bool,
    problems: QObjectList,
    installed_version: Option<Version>,
    /// What `problems` are of, which they're made again only when it changes, as QML may still be
    /// showing them.
    installed_problems: Vec<Problem>,
}

impl Default for ModRust {
    fn default() -> Self {
        Self {
            owner: QString::default(),
            name: QString::default(),
            donation_link: QString::default(),
            date_created: QDateTime::default(),
            is_deprecated: false,
            has_nsfw_content: false,
            categories: QStringList::default(),
            versions: QObjectList::default(),
            total_downloads: 0.0,
            version: std::ptr::null_mut(),
            display_version: std::ptr::null_mut(),
            enabled: true,
            user_installed: false,
            local: false,
            problems: QObjectList::default(),
            installed_version: None,
            installed_problems: Vec::new(),
        }
    }
}

/// A mod that a call returns, as a `Mod`, or null.
impl call::Output for Option<ModInfo> {
    fn return_from(self, call: Pin<&mut Call>) {
        call.return_object(self.map(new_mod));
    }
}

/// Mods that a call returns, as a list of `Mod`s.
impl call::Output for Vec<ModInfo> {
    fn return_from(self, call: Pin<&mut Call>) {
        call.return_objects(self.into_iter().map(new_mod));
    }
}

/// Makes a `Mod` to give QML.
pub fn new_mod(info: ModInfo) -> UniquePtr<Mod> {
    let mut object = qobject::new_mod_object();
    {
        let mut rust = object.pin_mut().rust_mut();
        rust.owner = QString::from(&info.owner);
        rust.name = QString::from(&info.name);
    }
    object.pin_mut().update(info);
    object
}

impl Mod {
    /// Updates the mod to what it is now, as an installed mod is when it's updated.
    pub fn update(mut self: Pin<&mut Self>, info: ModInfo) {
        let versions = info
            .versions
            .into_iter()
            .map(|version| new_version(self.as_mut(), version))
            .collect::<Vec<_>>();
        let installed_version = info.version.as_ref().map(|version| version.version_number);
        // an installed version that's unchanged keeps its object. An installed mod's past versions
        // stay its children, as QML may still be showing them.
        let version = match (info.version, self.installed_version) {
            (Some(_), Some(current)) if Some(current) == installed_version => self.version,
            (Some(version), _) => new_version(self.as_mut(), version).as_ptr(),
            (None, _) => std::ptr::null_mut(),
        };
        let installation = info.installation.unwrap_or(Installation {
            enabled: true,
            reason: Reason::Explicit,
            source: Source::Index,
            problems: Vec::new(),
        });
        if installation.problems != self.installed_problems {
            let problems = installation
                .problems
                .iter()
                .map(|problem| Child::adopt(self.as_mut(), new_problem(problem, false)))
                .collect::<Vec<_>>();
            let mut rust = self.as_mut().rust_mut();
            rust.problems = problems.iter().map(Child::as_qobject).collect();
            rust.installed_problems = installation.problems;
        }

        let mut rust = self.as_mut().rust_mut();
        rust.donation_link = info
            .donation_link
            .as_deref()
            .map(QString::from)
            .unwrap_or_default();
        rust.date_created = to_date_time(info.date_created);
        rust.is_deprecated = info.is_deprecated;
        rust.has_nsfw_content = info.has_nsfw_content;
        rust.categories = info.categories.iter().map(QString::from).collect();
        rust.total_downloads = info.total_downloads as f64;
        rust.versions = versions.iter().map(Child::as_qobject).collect();
        rust.version = version;
        rust.enabled = installation.enabled;
        rust.user_installed = installation.reason == Reason::Explicit;
        rust.local = installation.source == Source::Local;
        rust.installed_version = installed_version;
        rust.display_version = if version.is_null() {
            versions.first().map_or(std::ptr::null_mut(), Child::as_ptr)
        } else {
            version
        };
        self.changed();
    }

    pub fn key(&self) -> ModKey {
        ModKey::of(&self.owner, &self.name)
    }

    pub fn installed_version(&self) -> Option<Version> {
        self.installed_version
    }

    fn readme(&self, version: &QString) -> *mut Call {
        self.markdown(version, ModMarkdown::Readme)
    }

    fn changelog(&self, version: &QString) -> *mut Call {
        self.markdown(version, ModMarkdown::Changelog)
    }

    fn markdown(&self, version: &QString, document: ModMarkdown) -> *mut Call {
        let ModKey { owner, name } = self.key();
        let version = parse_version(version);
        call::spawn_with_task(move |task| async move {
            let app = super::app();
            let markdown = thunderstore::fetch_mod_markdown(
                Some(app),
                &slog_scope::logger(),
                &app.state::<Reqwest>(),
                &owner,
                &name,
                version?,
                document,
                Some(task),
            )
            .await?;
            anyhow::Ok(markdown.unwrap_or_default())
        })
    }
}

/// Makes a version of a mod as its child.
fn new_version(parent: Pin<&mut Mod>, info: VersionInfo) -> Child<ModVersion> {
    let mut object = qobject::new_version_object();
    {
        let mut rust = object.pin_mut().rust_mut();
        rust.version_number = QString::from(&info.version_number.to_string());
        rust.description = QString::from(&info.description);
        rust.dependencies = info.dependencies.iter().map(QString::from).collect();
        rust.downloads = info.downloads as f64;
        rust.date_created = to_date_time(info.date_created);
        rust.website_url = info
            .website_url
            .as_deref()
            .map(QString::from)
            .unwrap_or_default();
        rust.is_active = info.is_active;
        rust.file_size = info.file_size as f64;
    }
    Child::adopt(parent, object)
}

pub struct ModProblemRust {
    owner: QString,
    name: QString,
    kind: ModProblemKind,
    severity: ModProblemSeverity,
    dependency: QString,
    required_version: QString,
    installed_version: QString,
    latest_version: QString,
    is_new: bool,
}

impl Default for ModProblemRust {
    fn default() -> Self {
        Self {
            owner: QString::default(),
            name: QString::default(),
            kind: ModProblemKind::MissingDependency,
            severity: ModProblemSeverity::Warning,
            dependency: QString::default(),
            required_version: QString::default(),
            installed_version: QString::default(),
            latest_version: QString::default(),
            is_new: false,
        }
    }
}

/// Mods' problems that a call returns, as a list of `ModProblem`s.
impl call::Output for Vec<Problem> {
    fn return_from(self, call: Pin<&mut Call>) {
        call.return_objects(self.iter().map(|problem| new_problem(problem, false)));
    }
}

/// Makes a `ModProblem` to give QML. `is_new` is whether a plan causes it.
pub fn new_problem(problem: &Problem, is_new: bool) -> UniquePtr<ModProblem> {
    let version = |version: Version| QString::from(&version.to_string());
    let mut object = qobject::new_problem_object();
    let mut rust = object.pin_mut().rust_mut();
    rust.owner = QString::from(problem.id.owner.as_str());
    rust.name = QString::from(problem.id.name.as_str());
    rust.severity = match problem.severity() {
        Severity::Notice => ModProblemSeverity::Notice,
        Severity::Warning => ModProblemSeverity::Warning,
    };
    if let Some(dependency) = problem.dependency() {
        rust.dependency = QString::from(&dependency.id.to_string());
        rust.required_version = version(dependency.version);
    }
    rust.kind = match problem.kind {
        ProblemKind::MissingDependency(_) => ModProblemKind::MissingDependency,
        ProblemKind::DisabledDependency(_) => ModProblemKind::DisabledDependency,
        ProblemKind::IncompatibleDependency { installed, .. } => {
            rust.installed_version = version(installed);
            ModProblemKind::IncompatibleDependency
        }
        ProblemKind::Unlisted {
            version: installed,
            latest,
        } => {
            rust.installed_version = version(installed);
            rust.latest_version = latest.map(version).unwrap_or_default();
            ModProblemKind::Unlisted
        }
        ProblemKind::Deprecated => ModProblemKind::Deprecated,
    };
    rust.is_new = is_new;
    drop(rust);
    object
}

fn to_date_time(timestamp: Timestamp) -> QDateTime {
    QDateTime::from_msecs_since_epoch(timestamp.get().timestamp_millis(), &QTimeZone::utc())
}
