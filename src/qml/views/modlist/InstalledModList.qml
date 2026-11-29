import QtQuick
import QtQuick.Layouts
import Manderrow

// The mods installed in the profile, ported from InstalledModList in ModList.tsx.
Item {
    id: root

    property string game
    property Profile profile: null
    readonly property list<QtObject> installed: profile ? profile.mods : []

    /// The available updates: `[{ newMod, oldVersionNumber }]`, where `newMod` is the summary of a
    /// mod whose latest version isn't the one installed.
    property var updates: []
    /// The ModProblems of the installed mods' listings in the mod index, by mod id: those that
    /// it no longer lists as they're installed, or lists as deprecated.
    property var listingProblems: ({})
    property bool updatesLoading: false
    property Task checkUpdatesTask: null
    property int _updatesGeneration: 0

    /// Looks for updates to the installed mods, and for problems with their listings. With
    /// `refresh`, the mod index is refetched first.
    function checkUpdates(refresh: bool): var {
        const generation = ++_updatesGeneration;
        const profile = root.profile;
        if (!profile || profile.mods.length === 0) {
            updates = [];
            listingProblems = {};
            updatesLoading = false;
            return Promise.resolve();
        }
        updatesLoading = true;
        const fetch = ModIndex.fetch(game, refresh);
        checkUpdatesTask = Tasks.get(fetch.taskId);
        return Async.co(function* () {
            yield fetch;
            const newMods = yield profile.findUpdates();
            const problems = yield profile.findProblems();
            if (!root || generation !== root._updatesGeneration)
                return;
            root.updates = newMods.map(newMod => ({
                        newMod,
                        oldVersionNumber: profile.installedMod(newMod.owner, newMod.name).version.versionNumber
                    }));
            const byMod = {};
            for (const problem of problems) {
                const id = ModText.id(problem);
                byMod[id] = (byMod[id] ?? []).concat([problem]);
            }
            root.listingProblems = byMod;
            root.updatesLoading = false;
        }).catch(e => {
            if (!root)
                return;
            if (generation === root._updatesGeneration)
                root.updatesLoading = false;
            throw e;
        });
    }

    /// Opens the dialog to install a mod from a package's file, which `url` fills in if it isn't
    /// empty.
    function installFile(url: string) {
        localModDialog.active = true;
        const dialog = localModDialog.popup as LocalModDialog;
        if (url !== "")
            dialog.path = dialog.localPath(url);
        localModDialog.open();
    }

    Connections {
        target: root.profile
        function onModsChanged() {
            root.checkUpdates(false).catch(e => Ui.window.reportError(e));
        }
    }
    Component.onCompleted: checkUpdates(false).catch(e => Ui.window.reportError(e))

    ColumnLayout {
        visible: root.installed.length === 0
        anchors.centerIn: parent
        // centred within the page's padding, which the list leaves beside it
        anchors.horizontalCenterOffset: -Theme.rem / 2
        spacing: 0.5 * Theme.rem

        Text {
            Layout.alignment: Qt.AlignHCenter
            text: Strings.modlist.installed.no_mods_title
            color: Theme.neutral05
            font.family: Theme.font
            font.pixelSize: 1.5 * Theme.rem
            font.weight: Font.Bold
            font.variableAxes: ({ "wght": Font.Bold })
        }
        Text {
            Layout.alignment: Qt.AlignHCenter
            text: Strings.modlist.installed.no_mods_msg
            color: Theme.neutral20
            font.family: Theme.font
            font.pixelSize: Theme.rem
        }
        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: 0.5 * Theme.rem
            spacing: 0.5 * Theme.rem

            Btn {
                variant: "primary"
                text: Strings.modlist.installed.browse_btn
                onClicked: Router.setSearch({ "profile-tab": "mod-search" })
            }
            Btn {
                variant: "ghost"
                iconName: "file-input"
                text: Strings.modlist.installed.install_file_btn
                onClicked: root.installFile("")
            }
        }
    }

    ModListView {
        id: modListView
        visible: root.installed.length !== 0
        anchors.fill: parent
        game: root.game
        profile: root.profile
        multiselect: true
        listingProblems: root.listingProblems
        refresh: () => root.profile ? root.profile.refreshMods() : undefined
        // TODO: implement filter and sort
        fetcher: {
            const data = root.installed;
            return (game, query, sort) => ({
                    count: data.length,
                    mods: page => page === 0 ? data : [],
                    get: id => data.find(mod => Util.modIdEquals(mod, id))
                });
        }

        // their labels wrap when the line is short of space, as on the web
        trailingControls: Component {
            RowLayout {
                readonly property real minimumWidth: fileBtn.implicitWidth + spacing + updateControls.minimumWidth

                spacing: 0.5 * Theme.rem

                Btn {
                    id: fileBtn
                    Layout.fillHeight: true
                    variant: "ghost"
                    iconName: "file-input"
                    horizontalPadding: 0.6 * fontSize
                    tooltip: Strings.modlist.installed.install_file_btn
                    onClicked: root.installFile("")
                }

                Item {
                    id: updateControls

                    readonly property real minimumWidth: root.updates.length > 0 ? updatesBtn.minimumWidth : checkBtn.minimumWidth

                    Layout.fillWidth: true
                    Layout.minimumWidth: minimumWidth
                    Layout.preferredWidth: implicitWidth
                    implicitWidth: root.updates.length > 0 ? updatesBtn.implicitWidth : checkBtn.implicitWidth
                    implicitHeight: root.updates.length > 0 ? updatesBtn.implicitHeight : checkBtn.implicitHeight

                    AsyncButton {
                        id: checkBtn
                        visible: root.updates.length === 0
                        width: parent.width
                        btn.wrapText: true
                        variant: "ghost"
                        iconName: "refresh-cw"
                        text: Strings.modlist.installed.check_updates_btn
                        externalBusy: root.updatesLoading
                        progressMode: "external"
                        externalTask: root.checkUpdatesTask
                        action: () => root.checkUpdates(true)
                    }

                    Btn {
                        id: updatesBtn
                        visible: root.updates.length > 0
                        width: parent.width
                        wrapText: true
                        variant: "primary"
                        iconName: "circle-arrow-up"
                        iconFilled: true
                        text: Strings.modlist.installed.updates_available_btn
                        onClicked: updater.open()
                    }

                    PopupLoader {
                        id: updater
                        sourceComponent: UpdaterDialog {
                            objectName: "updaterDialog"
                            updates: root.updates
                            planner: modListView.planner
                        }
                    }
                }
            }
        }
    }

    // a package dropped onto the list is installed from its file
    DropArea {
        id: drop
        anchors.fill: parent
        keys: ["text/uri-list"]
        onDropped: event => {
            if (event.hasUrls)
                root.installFile(event.urls[0].toString());
        }

        Rectangle {
            visible: drop.containsDrag
            anchors.fill: parent
            radius: 0.5 * Theme.rem
            color: Theme.alpha(Theme.primary50, 0.1)
            border.color: Theme.primary50
            border.width: Ui.snapBorder(2)
        }
    }

    PopupLoader {
        id: localModDialog
        sourceComponent: LocalModDialog {
            objectName: "localModDialog"
            planner: modListView.planner
        }
    }
}
