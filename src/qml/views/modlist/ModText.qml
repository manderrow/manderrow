pragma Singleton
import QtQuick
import Manderrow

// Words for mods' problems and for the changes that plans make to mods, which the mod list and
// the plans' review share.
QtObject {
    /// A mod's id as plans take and give them, `Owner-Name`.
    function id(mod: var): string {
        return `${mod.owner}-${mod.name}`;
    }

    /// A mod's `{ owner, name }` from its id. Neither has a hyphen in it.
    function splitId(id: string): var {
        const i = id.indexOf("-");
        return {
            owner: id.slice(0, i),
            name: id.slice(i + 1)
        };
    }

    /// The names of mods, by their ids, for a sentence: the first few, and how many more.
    function names(ids: list<string>): string {
        const max = 3;
        const shown = ids.slice(0, max).map(id => splitId(id).name);
        if (ids.length > max)
            shown.push(Strings.modlist.plan.more_mods(ids.length - max));
        return shown.join(", ");
    }

    /// Compares two versions, `1.2.3`, as numbers: negative if `a` is older than `b`, positive if
    /// it's later, or 0 if they're the same.
    function compareVersions(a: string, b: string): int {
        const x = a.split(".").map(Number);
        const y = b.split(".").map(Number);
        for (let i = 0; i < Math.max(x.length, y.length); i++) {
            const d = (x[i] ?? 0) - (y[i] ?? 0);
            if (d !== 0)
                return d;
        }
        return 0;
    }

    /// Whether a problem may keep a mod from working, rather than only being worth knowing.
    function isWarning(problem: ModProblem): bool {
        return problem.severity === ModProblem.Warning;
    }

    /// What a problem is, as a sentence about the mod that has it.
    function problem(problem: ModProblem): string {
        const strings = Strings.modlist.problems;
        const dependency = problem.dependency === "" ? "" : splitId(problem.dependency).name;
        switch (problem.kind) {
        case ModProblem.MissingDependency:
            return strings.missing_dependency(dependency, problem.requiredVersion);
        case ModProblem.DisabledDependency:
            return strings.disabled_dependency(dependency);
        case ModProblem.IncompatibleDependency:
            return strings.incompatible_dependency(dependency, problem.requiredVersion, problem.installedVersion);
        case ModProblem.Unlisted:
            if (problem.latestVersion === "")
                return strings.unlisted_mod;
            // a latest version older than the one installed means that it was taken down
            if (compareVersions(problem.latestVersion, problem.installedVersion) < 0)
                return strings.unlisted_yanked(problem.installedVersion, problem.latestVersion);
            return strings.unlisted_version(problem.installedVersion);
        case ModProblem.Deprecated:
            return strings.deprecated;
        default:
            return "";
        }
    }

    /// The name of a kind of change, a ModChange.ModChangeKind.
    function changeKind(kind: int): string {
        const strings = Strings.modlist.plan.kind;
        switch (kind) {
        case ModChange.Install:
            return strings.install;
        case ModChange.Remove:
            return strings.remove;
        case ModChange.Upgrade:
            return strings.upgrade;
        case ModChange.Downgrade:
            return strings.downgrade;
        case ModChange.Reinstall:
            return strings.reinstall;
        case ModChange.Enable:
            return strings.enable;
        case ModChange.Disable:
            return strings.disable;
        default:
            return strings.adopt;
        }
    }

    /// The tone of the Badge of a kind of change.
    function changeTone(kind: int): string {
        switch (kind) {
        case ModChange.Install:
        case ModChange.Enable:
            return "ok";
        case ModChange.Remove:
            return "danger";
        case ModChange.Upgrade:
            return "primary";
        case ModChange.Downgrade:
            return "warn";
        default:
            return "neutral";
        }
    }

    /// Why a plan makes a change, from its `cause` and `causeMods`.
    function changeCause(change: var): string {
        const strings = Strings.modlist.plan.cause;
        const mods = names(change.causeMods);
        switch (change.cause) {
        case ModChange.Requested:
            return strings.requested;
        case ModChange.RequiredBy:
            return strings.required_by(mods);
        case ModChange.Unused:
            return strings.unused;
        case ModChange.Dependent:
            return strings.dependent(mods);
        case ModChange.CompatibleWith:
            return strings.compatible_with(mods);
        default:
            return "";
        }
    }

    /// The versions that a change is between, as "1.0.0 → 1.2.0", or the one it's about.
    function changeVersions(change: var): string {
        if (change.fromVersion === "" || change.toVersion === "" || change.fromVersion === change.toVersion)
            return change.toVersion || change.fromVersion;
        return `${change.fromVersion} → ${change.toVersion}`;
    }
}
