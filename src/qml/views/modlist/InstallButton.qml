import QtQuick
import Manderrow

// Installs a mod into the profile, ported from InstallButton in InstallationBtns.tsx, through the
// Planner, which asks first when that would change other mods. The progress shown is that of the
// mod's download.
AsyncButton {
    id: button

    /// A mod listing or summary, or a mod installed in the profile.
    required property Mod mod
    required property Planner planner
    /// The version to install, or empty for the latest that suits the other mods.
    property string versionNumber: ""

    progressMode: "task"
    downloadProgress: true
    btn.bgColor: Theme.primary40
    btn.activeBgColor: Theme.primary50

    action: showTask => button.planner.run(button.planner.profile.planInstall(button.mod.owner, button.mod.name, button.versionNumber), showTask)
}
