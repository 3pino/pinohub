//! Start at login (the OS's entry is made by tauri-plugin-autostart). The user's choice is kept in the config file
//! too: when the first start of a new version finds the OS's entry gone, it is made again.

use crate::data::store;
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

/// Call before the version is recorded (`tray::open_first_window`).
pub fn keep(app: &AppHandle) {
    let launcher = app.autolaunch();
    if launcher.is_enabled().unwrap_or(false) {
        // Also for the users who turned it on before this was kept
        if !store::autostart_wanted() {
            let _ = store::set_autostart_wanted(true);
        }
        return;
    }
    if store::autostart_wanted() && store::started_other_version(env!("CARGO_PKG_VERSION")) {
        if let Err(e) = launcher.enable() {
            crate::diag::warn(
                "autostart",
                &format!("start at login could not be made again ({e})"),
            );
        }
    }
}
