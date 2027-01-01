//! The user's choice of starting at login is kept in the settings too: an update can lose the OS's entry, which is then
//! made again at the first start of the new version.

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
