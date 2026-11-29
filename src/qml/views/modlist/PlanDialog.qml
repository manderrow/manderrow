pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import Manderrow

// Shows a plan of changes to a profile's mods to review before it's applied, with a PlanRow for
// each mod it involves. The user can change what it does to the mods they didn't ask about:
// whether to make each change, whether to remove or disable the mods that depend on those being
// removed or disabled too, and which version to use of a mod that others need different versions
// of. Each choice plans the changes again. A Planner opens it.
Dialog {
    id: dialog

    property Profile profile: null
    property ModPlan plan: null
    /// Whether the mods changed under the plan before this one, which it says.
    property bool stale: false
    /// Given the task of applying the plan, as AsyncButton's action is, or null.
    property var showTask: null
    /// Whether the changes are being planned again with a new choice.
    property bool choosing: false
    readonly property bool applying: applyButton.busy

    /// Called with whether the plan was applied, once it is, or once the dialog closes.
    property var _resolve: null
    /// The last change planned to each mod, by id, which shows for a mod that the user chose to
    /// keep as it is, though the plan no longer has it.
    property var _planned: ({})

    /// The rows: one for each mod that the plan changes, that the user chose to keep as it is,
    /// that depends on mods being removed or disabled, or that the plan leaves with problems that
    /// it didn't have, and for each mod that a plan before it changed, which the user's choices
    /// leave as it is. The changes asked for come first, then the rest by id, so that rows stay
    /// put as the user makes choices. See PlanRow.row.
    readonly property var rows: {
        const plan = dialog.plan;
        if (!plan)
            return [];
        const rows = new Map();
        const row = (owner, name) => {
            const id = `${owner}-${name}`;
            if (!rows.has(id))
                rows.set(id, {
                    id,
                    owner,
                    name,
                    change: null,
                    applied: true,
                    kept: false,
                    dropped: false,
                    dependent: null,
                    problems: [],
                    conflict: null
                });
            return rows.get(id);
        };
        for (const object of plan.changes) {
            const change = object as ModChange;
            row(change.owner, change.name).change = change;
        }
        for (const id of plan.kept) {
            const parts = ModText.splitId(id);
            const kept = row(parts.owner, parts.name);
            kept.change = dialog._planned[id] ?? null;
            kept.applied = false;
            kept.kept = true;
        }
        for (const object of plan.dependents) {
            const dependent = object as ModDependent;
            row(dependent.owner, dependent.name).dependent = dependent;
        }
        for (const object of plan.problems) {
            const problem = object as ModProblem;
            if (problem.isNew)
                row(problem.owner, problem.name).problems.push(problem);
        }
        for (const object of plan.conflicts) {
            const conflict = object as ModConflict;
            row(conflict.owner, conflict.name).conflict = conflict;
        }
        for (const id of Object.keys(dialog._planned)) {
            if (rows.has(id))
                continue;
            const parts = ModText.splitId(id);
            const dropped = row(parts.owner, parts.name);
            dropped.change = dialog._planned[id];
            dropped.applied = false;
            dropped.dropped = true;
        }
        const requested = row => row.applied && row.change !== null && row.change.cause === ModChange.Requested;
        return [...rows.values()].sort((a, b) => requested(b) - requested(a) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
    }

    /// Shows a plan, as a Planner does, and calls `resolve` with whether it was applied.
    function start(profile: Profile, plan: ModPlan, stale: bool, showTask: var, resolve: var) {
        dialog.profile = profile;
        dialog.showTask = showTask;
        dialog._resolve = resolve;
        dialog._planned = {};
        setPlan(plan, stale);
    }

    function setPlan(plan: ModPlan, stale: bool) {
        const planned = Object.assign({}, _planned);
        for (const object of plan.changes) {
            const change = object as ModChange;
            // copied, as the change goes with its plan
            planned[ModText.id(change)] = {
                kind: change.kind,
                fromVersion: change.fromVersion,
                toVersion: change.toVersion,
                cause: change.cause,
                causeMods: change.causeMods,
                canKeep: change.canKeep
            };
        }
        _planned = planned;
        dialog.stale = stale;
        dialog.plan = plan;
    }

    /// Plans the changes again with a choice for one mod: a ModPlan.ModChoice, with the version to
    /// use for ModPlan.Use.
    function choose(owner: string, name: string, choice: int, version: string) {
        choosing = true;
        Async.promise(plan.choose(owner, name, choice, version)).then(next => {
            if (!dialog)
                return;
            dialog.choosing = false;
            dialog.setPlan(next, dialog.stale);
        }, e => {
            if (!dialog)
                return;
            dialog.choosing = false;
            Ui.window.reportError(e);
        });
    }

    function finish(applied: bool) {
        const resolve = _resolve;
        _resolve = null;
        if (resolve)
            resolve(applied);
        close();
    }

    maxWidth: 40 * Theme.rem
    padding: 0.75 * Theme.rem
    hideCloseBtn: applying
    closePolicy: applying ? Popup.NoAutoClose : Popup.CloseOnEscape | Popup.CloseOnPressOutside
    onClosed: finish(false)

    ColumnLayout {
        width: parent.width
        spacing: 0.75 * Theme.rem

        SText {
            Layout.fillWidth: true
            horizontalAlignment: TextEdit.AlignHCenter
            text: Strings.modlist.plan.title
            color: Theme.neutral10
            font.pixelSize: 1.5 * Theme.rem
            font.weight: Font.Medium
            font.variableAxes: ({ "wght": Font.Medium })
        }

        SText {
            Layout.fillWidth: true
            visible: dialog.plan !== null && dialog.plan.needsConfirmation
            horizontalAlignment: TextEdit.AlignHCenter
            wrapMode: TextEdit.Wrap
            text: Strings.modlist.plan.subtitle
            color: Theme.neutral20
            font.pixelSize: 0.9 * Theme.rem
        }

        Notice {
            Layout.fillWidth: true
            visible: dialog.stale
            tone: "primary"
            text: Strings.modlist.plan.stale_msg
        }

        Notice {
            Layout.fillWidth: true
            visible: dialog.plan !== null && dialog.plan.skipped.length !== 0
            tone: "warn"
            text: Strings.modlist.plan.skipped_title

            Repeater {
                model: dialog.plan ? dialog.plan.skipped : []

                delegate: SText {
                    required property string modelData
                    Layout.fillWidth: true
                    text: "• " + modelData
                    wrapMode: TextEdit.Wrap
                    color: Theme.neutral10
                    font.pixelSize: 0.9 * Theme.rem
                }
            }
        }

        SText {
            Layout.fillWidth: true
            visible: dialog.rows.length === 0
            horizontalAlignment: TextEdit.AlignHCenter
            text: Strings.modlist.plan.no_changes_msg
            color: Theme.neutral20
        }

        // the rows, in a box like the updater's
        Item {
            Layout.fillWidth: true
            visible: dialog.rows.length !== 0
            implicitHeight: list.height + 2 * Ui.hairline

            BoxBackground {
                radius: 0.5 * Theme.rem
                border.color: Theme.neutral70
            }

            ListView {
                id: list
                objectName: "planRows"
                x: Ui.hairline
                y: Ui.hairline
                width: parent.width - 2 * Ui.hairline
                height: Math.min(contentHeight, (Ui.window ? Ui.window.height : 600) * 0.55)
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                // dimmed while the changes are planned again
                opacity: dialog.choosing ? 0.6 : 1
                ScrollBar.vertical: AppScrollBar {
                    id: bar
                }
                WheelScroll {}
                // one stop in the Tab order, whose items the arrow keys move between
                FocusGroup {
                    view: list
                }
                model: dialog.rows

                delegate: PlanRow {
                    required property var modelData
                    required property int index

                    width: list.width - bar.gutter
                    row: modelData
                    profile: dialog.profile
                    shaded: index % 2 === 1
                    first: index === 0
                    last: index === dialog.rows.length - 1
                    busy: dialog.choosing || dialog.applying
                    onChose: (choice, version) => dialog.choose(modelData.owner, modelData.name, choice, version)
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 0.5 * Theme.rem

            // what it comes to
            SText {
                Layout.fillWidth: true
                wrapMode: TextEdit.Wrap
                text: {
                    const plan = dialog.plan;
                    if (!plan || plan.changes.length === 0)
                        return "";
                    const strings = Strings.modlist.plan;
                    const count = plan.changes.length;
                    const parts = [count === 1 ? strings.change_count_single(count) : strings.change_count_plural(count)];
                    if (plan.downloadSize > 0)
                        parts.push(strings.download_size(Util.humanizeFileSize(plan.downloadSize, true)));
                    return parts.join(" · ");
                }
                color: Theme.neutral20
                font.pixelSize: 0.9 * Theme.rem
            }

            Btn {
                variant: "ghost"
                enabled: !dialog.applying
                text: Strings.global.phrases.cancel
                onClicked: dialog.close()
            }
            AsyncButton {
                id: applyButton
                objectName: "planApply"
                variant: "primary"
                text: Strings.modlist.plan.apply_btn
                progressMode: "task"
                btn.enabled: !busy && !dialog.choosing && dialog.plan !== null && dialog.plan.changes.length !== 0
                action: showTask => {
                    const applying = dialog.plan.apply();
                    const task = Tasks.get(applying.taskId);
                    showTask(task);
                    if (dialog.showTask)
                        dialog.showTask(task);
                    return Async.promise(applying).then(replanned => {
                        if (!dialog)
                            return;
                        if (replanned === null) {
                            dialog.finish(true);
                            return;
                        }
                        // the mods changed since it was planned, so what it would do now is shown,
                        // without what was planned for them before
                        dialog._planned = {};
                        dialog.setPlan(replanned, true);
                    });
                }
            }
        }
    }
}
