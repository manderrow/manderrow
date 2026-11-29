import QtQuick
import Manderrow

// Enables or disables a mod installed in a profile, through its Planner, which asks first when that
// would leave other mods without it. It switches over as soon as it's toggled, and back if the
// change isn't made.
ToggleSwitch {
    id: root

    required property Mod mod
    required property Planner planner

    /// The state it switched to, while the change is being made.
    property bool _target: false
    property bool _changing: false

    checked: _changing ? _target : mod.enabled
    busy: _changing
    tooltip: mod.enabled ? Strings.modlist.installed.disable_tooltip : Strings.modlist.installed.enable_tooltip

    onToggled: on => {
        const profile = planner.profile;
        const ids = [ModText.id(mod)];
        _target = on;
        _changing = true;
        const done = () => {
            // the switch may have been destroyed by the time this runs
            if (root)
                root._changing = false;
        };
        planner.run(on ? profile.planEnable(ids) : profile.planDisable(ids), null).then(done, e => {
            done();
            Ui.window.reportError(e);
        });
    }
}
