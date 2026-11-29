import QtQuick
import Manderrow

// Marks a mod that has problems, which its tooltip lists: with a warning sign if any may keep it
// from working, or else with an info sign.
Icon {
    id: root

    /// The mod's ModProblems.
    property var problems: []
    readonly property bool warning: problems.some(problem => ModText.isWarning(problem))

    visible: problems.length !== 0
    name: warning ? "triangle-alert" : "info"
    color: warning ? Theme.warn5 : Theme.neutral30

    HoverHandler {
        id: hover
    }
    Tip {
        text: root.problems.map(problem => ModText.problem(problem)).join("\n")
        shown: hover.hovered
    }
}
