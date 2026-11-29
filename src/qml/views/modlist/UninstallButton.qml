import QtQuick
import Manderrow

// Uninstalls a mod from the profile, ported from UninstallButton in InstallationBtns.tsx, through
// the Planner, which asks first when other mods depend on it, or would no longer be needed.
AsyncButton {
    id: button

    /// The mod installed in the profile.
    required property Mod mod
    required property Planner planner

    signal uninstalled

    btn.bgColor: Theme.danger4
    btn.activeBgColor: Theme.danger5

    action: () => button.planner.run(button.planner.profile.planRemove([ModText.id(button.mod)]), null).then(removed => {
        // the button may have been destroyed by the time this runs
        if (removed && button)
            button.uninstalled();
    })
}
