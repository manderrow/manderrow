import QtQuick
import Manderrow

// A short label in a tinted pill, like a tag.
Item {
    id: badge

    property string text
    /// The color: "neutral", "primary", "ok", "warn", or "danger".
    property string tone: "neutral"
    property real fontSize: 0.75 * Theme.rem

    readonly property color toneColor: Theme.tone(tone)
    /// The text's color: the tone, lighter on dark backgrounds and darker on light ones.
    readonly property color textColor: tone === "neutral" ? Theme.neutral15 : Theme.lighten(toneColor, Theme.dark ? 20 : -20)

    implicitWidth: Math.ceil(label.implicitWidth) + 1.2 * fontSize
    implicitHeight: Math.ceil(label.implicitHeight) + 0.3 * fontSize

    Rectangle {
        anchors.fill: parent
        radius: height / 2
        color: Theme.alpha(badge.toneColor, 0.2)

        PixelSnap {}
    }

    Text {
        id: label
        anchors.centerIn: parent
        text: badge.text
        color: badge.textColor
        font.family: Theme.font
        font.pixelSize: badge.fontSize
        font.weight: Font.Medium
        font.variableAxes: ({ "wght": Font.Medium })
    }
}
