pragma ComponentBehavior: Bound
import QtQuick
import Manderrow

// Makes changes to a profile's mods through ModPlans of them. A plan that only does what was asked
// is applied straight away, and any other is shown in a PlanDialog to review, adjust, and confirm
// first: one that changes or removes other mods, or leaves mods that may not work.
Item {
    id: planner

    /// The profile whose mods are changed.
    property Profile profile: null

    /// Plans changes and makes them. `planning` is the call that plans them, like
    /// `profile.planInstall(…)`'s, and `showTask`, if given, is given the task of making them, as
    /// AsyncButton's action is. Returns a promise of whether they were made, which they aren't if
    /// the user cancels them.
    function run(planning: Call, showTask: var): var {
        return Async.co(function* () {
            const plan = yield planning;
            if (plan.needsConfirmation || plan.skipped.length !== 0)
                return yield planner.review(plan, showTask, false);
            const applying = plan.apply();
            if (showTask)
                showTask(Tasks.get(applying.taskId));
            const replanned = yield applying;
            // the mods changed since it was planned, so what it would do now is shown instead
            return replanned === null ? true : yield planner.review(replanned, showTask, true);
        });
    }

    /// The review being shown, which the next waits for: a promise that settles once it closes.
    property var _reviewing: Promise.resolve()

    /// Shows a plan to review, once any shown before it is done with, which says that the mods
    /// changed under the plan before it if `stale`. Returns a promise of whether it was applied.
    function review(plan: ModPlan, showTask: var, stale: bool): var {
        const reviewed = _reviewing.then(() => new Promise(resolve => {
            dialog.active = true;
            (dialog.popup as PlanDialog).start(planner.profile, plan, stale, showTask ?? null, resolve);
            dialog.open();
        }));
        _reviewing = reviewed;
        return reviewed;
    }

    PopupLoader {
        id: dialog
        sourceComponent: PlanDialog {
            objectName: "planDialog"
        }
    }
}
