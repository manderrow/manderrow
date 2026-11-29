pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Manderrow

// A mod in a PlanDialog: what the plan does to it and why, the problems it would leave it with,
// and the choices the user has about it. A mod that may not work afterwards is marked along its
// left edge.
Item {
    id: planRow

    /// What the plan has for the mod, `{ id, owner, name, change, applied, kept, dropped,
    /// dependent, problems, conflict }`:
    /// - `change`: its ModChange. If `applied` is false, it's a copy of the change that a plan
    ///   before had for it, or null: the user chose not to make it (`kept` is true), or their
    ///   choices about other mods left it out (`dropped` is true).
    /// - `dependent`: its ModDependent, if it depends on mods being removed or disabled.
    /// - `problems`: the ModProblems that the plan leaves it with, which it didn't have.
    /// - `conflict`: its ModConflict, if other mods need different versions of it.
    required property var row
    property Profile profile: null
    /// Whether its background is shaded, as every other row's is.
    property bool shaded: false
    property bool first: false
    property bool last: false
    /// Takes no choices, as while the plan is being made again or applied.
    property bool busy: false

    /// The user made a choice about the mod: a ModPlan.ModChoice, with the version to use for
    /// ModPlan.Use.
    signal chose(int choice, string version)

    readonly property var change: row.change
    readonly property ModDependent dependent: row.dependent
    readonly property ModConflict conflict: row.conflict
    /// Whether the mod may not work afterwards.
    readonly property bool broken: row.problems.some(problem => ModText.isWarning(problem))
    /// The mod as it's installed now, if it is.
    readonly property Mod installed: profile && profile.mods ? profile.installedMod(row.owner, row.name) : null
    /// The version it's shown with: the one it changes to or from, or the one installed.
    readonly property string version: change ? change.toVersion || change.fromVersion : installed ? installed.version.versionNumber : ""

    /// Whether it's removed or disabled along with the mods it depends on, as the user chose.
    readonly property bool followed: change !== null && row.applied && change.cause === ModChange.Dependent
    /// What its switch turns on and off: "follow", whether it's removed or disabled along with the
    /// mods it depends on that are, or "change", whether to make a change that the user didn't ask
    /// for. It has none if it's "".
    readonly property string switchRole: {
        if (followed || dependent !== null)
            return "follow";
        if (row.kept || (change !== null && row.applied && change.canKeep))
            return "change";
        return "";
    }
    readonly property bool switchedOn: switchRole === "follow" ? followed : change !== null && row.applied
    /// The kind of change it has, or would have if it were switched on, or -1 if there's none.
    readonly property int kind: change ? change.kind : dependent ? (dependent.action === ModDependent.Remove ? ModChange.Remove : ModChange.Disable) : -1

    function toggle(on: bool) {
        if (switchRole === "follow")
            // following is undone by leaving the mod to the plan
            chose(on ? ModPlan.Follow : ModPlan.Planned, "");
        else
            chose(on ? ModPlan.Planned : ModPlan.Keep, "");
    }

    /// Why the plan does what it does to it.
    readonly property string reason: {
        const strings = Strings.modlist.plan;
        if (row.kept)
            return change ? `${strings.kept_msg} · ${ModText.changeCause(change)}` : strings.kept_msg;
        if (row.dropped)
            return strings.dropped_msg;
        const reasons = [];
        if (change)
            reasons.push(ModText.changeCause(change));
        if (dependent) {
            const of = ModText.names(dependent.of);
            reasons.push(dependent.action === ModDependent.Remove ? strings.dependent_remove_msg(of) : strings.dependent_disable_msg(of));
        }
        return reasons.length !== 0 ? reasons.join(" · ") : strings.unchanged_msg;
    }

    implicitHeight: content.implicitHeight + Theme.rem

    Rectangle {
        anchors.fill: parent
        topLeftRadius: planRow.first ? 4 : 0
        topRightRadius: planRow.first ? 4 : 0
        bottomLeftRadius: planRow.last ? 4 : 0
        bottomRightRadius: planRow.last ? 4 : 0
        color: planRow.shaded ? Theme.neutral85 : "transparent"
    }

    // the mark of a mod that may not work
    Rectangle {
        visible: planRow.broken
        width: 3
        height: parent.height
        color: Theme.warn5
    }

    RowLayout {
        id: content
        anchors.fill: parent
        anchors.margins: 0.5 * Theme.rem
        anchors.leftMargin: 0.75 * Theme.rem
        spacing: 0.75 * Theme.rem

        RoundedImage {
            Layout.alignment: Qt.AlignTop
            Layout.preferredWidth: 2.5 * Theme.rem
            Layout.preferredHeight: 2.5 * Theme.rem
            radius: 4
            source: planRow.version !== "" ? Util.getIconUrl(Util.getQualifiedModName(planRow.row.owner, planRow.row.name, planRow.version)) : ""
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            spacing: 0.2 * Theme.rem

            // the name and owner
            RowLayout {
                Layout.fillWidth: true
                spacing: 0.35 * Theme.rem

                Text {
                    Layout.fillWidth: true
                    Layout.maximumWidth: Math.ceil(implicitWidth)
                    text: planRow.row.name
                    elide: Text.ElideRight
                    color: Theme.neutral10
                    font.family: Theme.font
                    font.pixelSize: 0.95 * Theme.rem
                    font.weight: Font.Medium
                    font.variableAxes: ({ "wght": Font.Medium })
                }
                Text {
                    text: "•"
                    color: Theme.neutral60
                    font.pixelSize: 0.75 * Theme.rem
                }
                Text {
                    text: planRow.row.owner
                    color: Theme.neutral30
                    font.family: Theme.font
                    font.pixelSize: 0.85 * Theme.rem
                }
                Item {
                    Layout.fillWidth: true
                }
            }

            // what happens to it
            RowLayout {
                spacing: 0.5 * Theme.rem
                // dimmed while switched off
                opacity: planRow.kind !== -1 && !planRow.switchedOn ? 0.55 : 1

                Badge {
                    visible: planRow.kind !== -1
                    text: ModText.changeKind(planRow.kind)
                    tone: ModText.changeTone(planRow.kind)
                }
                Text {
                    text: planRow.change ? ModText.changeVersions(planRow.change) : planRow.version
                    color: Theme.neutral20
                    font.family: Theme.font
                    font.pixelSize: 0.85 * Theme.rem
                }
            }

            Text {
                Layout.fillWidth: true
                text: planRow.reason
                wrapMode: Text.Wrap
                color: Theme.neutral30
                font.family: Theme.font
                font.pixelSize: 0.85 * Theme.rem
            }

            // the problems it would have
            Repeater {
                model: planRow.row.problems

                delegate: RowLayout {
                    id: problemLine

                    required property ModProblem modelData
                    readonly property bool warning: ModText.isWarning(modelData)
                    readonly property color color: warning ? Theme.lighten(Theme.warn5, Theme.dark ? 10 : -15) : Theme.neutral20

                    Layout.fillWidth: true
                    spacing: 0.35 * Theme.rem

                    Icon {
                        Layout.alignment: Qt.AlignTop
                        name: problemLine.warning ? "triangle-alert" : "info"
                        size: 0.85 * Theme.rem
                        color: problemLine.color
                    }
                    Text {
                        Layout.fillWidth: true
                        text: ModText.problem(problemLine.modelData)
                        wrapMode: Text.Wrap
                        color: problemLine.color
                        font.family: Theme.font
                        font.pixelSize: 0.85 * Theme.rem
                    }
                }
            }

            // the version to use, where mods need different ones
            Loader {
                active: planRow.conflict !== null
                visible: active
                Layout.fillWidth: true
                Layout.topMargin: 0.25 * Theme.rem

                sourceComponent: ColumnLayout {
                    spacing: 0.25 * Theme.rem

                    Text {
                        Layout.fillWidth: true
                        text: Strings.modlist.plan.conflict_msg
                        wrapMode: Text.Wrap
                        color: Theme.neutral10
                        font.family: Theme.font
                        font.pixelSize: 0.85 * Theme.rem
                    }
                    SelectDropdown {
                        objectName: "conflictVersion"
                        enabled: !planRow.busy
                        placement: "bottom-start"
                        optionFontSize: 0.85 * Theme.rem
                        trigger.fontSize: 0.85 * Theme.rem
                        trigger.borderColor: Theme.neutral60
                        trigger.activeBorderColor: Theme.neutral60
                        trigger.borderWidth: 1
                        options: {
                            const strings = Strings.modlist.plan;
                            return planRow.conflict.options.map(object => {
                                const option = object as ModConflictOption;
                                const notes = [];
                                if (option.suits.length !== 0)
                                    notes.push(strings.conflict_suits(ModText.names(option.suits)));
                                if (option.breaks.length !== 0)
                                    notes.push(strings.conflict_breaks(ModText.names(option.breaks)));
                                return {
                                    label: option.version,
                                    secondary: notes.join(" · "),
                                    value: option.version,
                                    selected: option.chosen
                                };
                            });
                        }
                        onChanged: value => planRow.chose(ModPlan.Use, value)
                    }
                }
            }
        }

        ToggleSwitch {
            visible: planRow.switchRole !== ""
            Layout.alignment: Qt.AlignVCenter
            checked: planRow.switchedOn
            enabled: !planRow.busy
            tooltip: {
                const strings = Strings.modlist.plan;
                if (planRow.switchRole !== "follow")
                    return strings.apply_change_tooltip;
                const removes = planRow.dependent ? planRow.dependent.action === ModDependent.Remove : planRow.kind === ModChange.Remove;
                return removes ? strings.follow_remove_tooltip : strings.follow_disable_tooltip;
            }
            onToggled: on => planRow.toggle(on)
        }
    }
}
