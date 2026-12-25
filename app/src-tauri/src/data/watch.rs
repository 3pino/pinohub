//! A change of settings.jsonc made by hand takes effect at once.

use super::{store, Layout};
use crate::server::ServerLink;
use crate::tunnel::Tunnel;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tauri_kit::config_watch::{ConfigWatcher, DEFAULT_DEBOUNCE};

/// The event the screen hears after settings.jsonc changed. Its payload is what is wrong with the file, or null.
const SETTINGS_EVENT: &str = "pinohub://settings";

/// Keeps the watch for as long as pinohub runs.
struct Watch(#[allow(dead_code)] Mutex<ConfigWatcher>);

/// Starts watching, with the unified folder.
pub(crate) fn start(app: &AppHandle, layout: &Layout) {
    let Some(paths) = layout.unified() else {
        return;
    };
    let path = paths.settings_jsonc();
    let (handle, layout) = (app.clone(), layout.clone());
    let watcher = ConfigWatcher::start(
        path,
        DEFAULT_DEBOUNCE,
        None,
        move |_| apply(&handle, &layout),
        |e| crate::diag::warn("data", &format!("cannot read settings.jsonc ({e})")),
    );
    match watcher {
        Ok(watcher) => {
            app.manage(Watch(Mutex::new(watcher)));
        }
        Err(e) => crate::diag::warn("data", &format!("cannot watch settings.jsonc ({e})")),
    }
}

/// Gives the parts that keep a value the file's ones. Also after pinohub's own writes: nothing changes then.
fn apply(app: &AppHandle, layout: &Layout) {
    let problem = store::settings_changed_in(layout);
    if let Some(tunnel) = app.try_state::<Tunnel>() {
        tunnel.follow_settings();
    }
    if let Some(link) = app.try_state::<ServerLink>() {
        link.follow_url(store::server_url_in(layout));
    }
    let _ = app.emit(SETTINGS_EVENT, problem);
}

/// What is wrong with settings.jsonc, for the screen.
#[tauri::command]
pub fn settings_error() -> Option<String> {
    store::settings_problem_in(&super::layout()?)
}
