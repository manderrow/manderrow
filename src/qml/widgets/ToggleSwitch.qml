import QtQuick
import QtQuick.Effects
import Manderrow

// An on/off switch in the style of iOS's: a pill-shaped track that fills with color as a round
// knob slides across it, and whose knob stretches toward the middle while it's pressed.
//
// It doesn't toggle itself: `toggled` asks for the new state, and `checked` should follow, as with
// Checkbox.
Item {
    id: toggle

    property bool checked: false
    /// The track's height, which sizes the rest as iOS does: 31 high by 51 wide, with a knob of 27.
    property real size: 1.25 * Theme.rem
    /// Takes no input, as while the change it asked for is being made.
    property bool busy: false
    property color onColor: Theme.primary50
    property color offColor: Theme.neutral70
    property color knobColor: "white"
    property string tooltip

    signal toggled(bool checked)

    readonly property bool pressed: tap.pressed
    readonly property real _inset: 2 / 31 * size
    readonly property real _knobSize: size - 2 * _inset
    /// How much wider the knob is while pressed.
    readonly property real _stretch: pressed && !busy ? 7 / 27 * _knobSize : 0

    implicitWidth: 51 / 31 * size
    implicitHeight: size
    activeFocusOnTab: enabled
    opacity: enabled ? 1 : 0.5
    Accessible.role: Accessible.CheckBox
    Accessible.checkable: true
    Accessible.checked: checked
    Accessible.name: tooltip
    Accessible.onToggleAction: _toggle()
    Accessible.onPressAction: _toggle()

    function _toggle() {
        if (enabled && !busy)
            toggled(!checked);
    }

    Keys.onSpacePressed: _toggle()
    Keys.onReturnPressed: _toggle()
    Keys.onEnterPressed: _toggle()

    Rectangle {
        id: track
        anchors.fill: parent
        radius: height / 2
        color: toggle.checked ? toggle.onColor : toggle.offColor

        Behavior on color {
            SmoothColorAnimation {
                duration: 250
            }
        }

        PixelSnap {}

        FocusRing {
            target: toggle
            radius: parent.radius + 3
            anchors.margins: -3
        }
    }

    RectangularShadow {
        anchors.fill: knob
        radius: knob.radius
        offset.y: 0.1 * toggle.size
        blur: 0.25 * toggle.size
        color: Qt.rgba(0, 0, 0, 0.25)
    }

    Rectangle {
        id: knob
        y: toggle._inset
        width: toggle._knobSize + toggle._stretch
        height: toggle._knobSize
        // stretched toward the middle, from the side it's on
        x: toggle.checked ? toggle.width - toggle._inset - width : toggle._inset
        radius: height / 2
        color: toggle.knobColor

        Behavior on x {
            SmoothNumberAnimation {
                duration: 250
            }
        }
        Behavior on width {
            SmoothNumberAnimation {
                duration: 150
            }
        }
    }

    TapHandler {
        id: tap
        enabled: !toggle.busy
        // takes the press for itself, so that what it's in, like a list item, doesn't also act on it
        gesturePolicy: TapHandler.ReleaseWithinBounds
        onTapped: toggle._toggle()
    }
    HoverHandler {
        id: hover
        cursorShape: !toggle.enabled ? Qt.ForbiddenCursor : toggle.busy ? Qt.BusyCursor : Qt.PointingHandCursor
    }

    Tip {
        text: toggle.tooltip
        shown: hover.hovered || (toggle.activeFocus && Ui.focusVisible)
    }
}
