import QtQuick
import QtQuick.Layouts
import Manderrow

// A message in a tinted box with an icon, for something to know before going on. Children are
// placed below the message.
Item {
    id: notice

    property string text
    /// The color, as Badge's: "neutral", "primary", "ok", "warn", or "danger".
    property string tone: "primary"
    property string iconName: tone === "warn" || tone === "danger" ? "triangle-alert" : "info"
    property real fontSize: 0.9 * Theme.rem
    readonly property real padding: 0.5 * Theme.rem
    default property alias extra: column.data

    readonly property color toneColor: Theme.tone(tone)

    implicitWidth: row.implicitWidth + 2 * padding
    implicitHeight: row.implicitHeight + 2 * padding

    BoxBackground {
        radius: 0.5 * Theme.rem
        color: Theme.alpha(notice.toneColor, 0.12)
        border.color: Theme.alpha(notice.toneColor, 0.45)
    }

    RowLayout {
        id: row
        anchors.fill: parent
        anchors.margins: notice.padding
        spacing: 0.5 * Theme.rem

        Icon {
            Layout.alignment: Qt.AlignTop
            name: notice.iconName
            size: notice.fontSize
            color: Theme.lighten(notice.toneColor, Theme.dark ? 15 : -15)
        }

        ColumnLayout {
            id: column
            Layout.fillWidth: true
            spacing: 0.25 * Theme.rem

            SText {
                Layout.fillWidth: true
                visible: notice.text !== ""
                text: notice.text
                wrapMode: TextEdit.Wrap
                color: Theme.neutral10
                font.pixelSize: notice.fontSize
            }
        }
    }
}
