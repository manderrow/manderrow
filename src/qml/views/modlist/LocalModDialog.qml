pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Dialogs
import QtQuick.Layouts
import Manderrow

// Installs a mod from the zip file of a Thunderstore package, through the Planner, which asks
// first when that would change other mods.
Dialog {
    id: dialog

    property Planner planner: null
    /// The package's path.
    property string path: ""

    /// The path of a file from a `file:` URL, as file dialogs and drops give them.
    function localPath(url: string): string {
        if (!url.startsWith("file:"))
            return url;
        const path = decodeURIComponent(url.replace(/^file:(\/\/[^/]*)?/, ""));
        // on Windows, `file:///C:/…`
        return /^\/[A-Za-z]:/.test(path) ? path.slice(1) : path;
    }

    maxWidth: 32 * Theme.rem

    component Label: Text {
        color: Theme.neutral05
        font.family: Theme.font
        font.pixelSize: 0.9 * Theme.rem
    }

    ColumnLayout {
        width: parent.width
        spacing: 0.75 * Theme.rem

        SText {
            Layout.fillWidth: true
            horizontalAlignment: TextEdit.AlignHCenter
            text: Strings.modlist.installed.install_file_title
            color: Theme.neutral10
            font.pixelSize: 1.5 * Theme.rem
            font.weight: Font.Medium
            font.variableAxes: ({ "wght": Font.Medium })
        }

        SText {
            Layout.fillWidth: true
            wrapMode: TextEdit.Wrap
            text: Strings.modlist.installed.install_file_msg
            color: Theme.neutral20
            font.pixelSize: 0.9 * Theme.rem
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0.25 * Theme.rem

            Label {
                text: Strings.modlist.installed.install_file_path_label
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 0.25 * Theme.rem

                Field {
                    id: pathField
                    Layout.fillWidth: true
                    text: dialog.path
                    placeholderText: "Owner-Name-1.0.0.zip"
                    onTextEdited: dialog.path = text
                }
                Btn {
                    variant: "ghost"
                    iconName: "folder-open"
                    text: Strings.modlist.installed.install_file_browse_btn
                    radius: 4
                    onClicked: fileDialog.open()
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0.25 * Theme.rem

            Label {
                text: Strings.modlist.installed.install_file_owner_label
            }
            Field {
                id: ownerField
                Layout.fillWidth: true
                placeholderText: "Local"
            }
            Text {
                Layout.fillWidth: true
                text: Strings.modlist.installed.install_file_owner_msg
                wrapMode: Text.Wrap
                color: Theme.neutral30
                font.family: Theme.font
                font.pixelSize: 0.8 * Theme.rem
            }
        }

        RowLayout {
            Layout.alignment: Qt.AlignRight
            spacing: 0.5 * Theme.rem

            Btn {
                variant: "ghost"
                text: Strings.global.phrases.cancel
                onClicked: dialog.close()
            }
            AsyncButton {
                variant: "primary"
                text: Strings.modlist.online.install_btn
                progressMode: "task"
                downloadProgress: true
                btn.enabled: !busy && dialog.path !== "" && dialog.planner !== null
                action: showTask => {
                    const owner = ownerField.text !== "" ? ownerField.text : ownerField.placeholderText;
                    const planning = dialog.planner.profile.planInstallFile(dialog.path, owner);
                    return dialog.planner.run(planning, showTask).then(installed => {
                        if (installed && dialog)
                            dialog.close();
                    });
                }
            }
        }
    }

    FileDialog {
        id: fileDialog
        title: Strings.modlist.installed.install_file_title
        nameFilters: [Strings.modlist.installed.install_file_filter]
        onAccepted: dialog.path = dialog.localPath(selectedFile.toString())
    }
}
