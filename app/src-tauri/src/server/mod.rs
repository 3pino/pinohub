//! The link to 3pino Works Server on a PC (Linux and Windows): one WebSocket while pinohub runs (the
//! window closed included: pinohub stays in the tray), and the server's HTTP API for the clips. The
//! Android side is the Kotlin plugin (push/); the screen calls the same commands on both
//! (`server_test`, `clips_list`, `clip_send_text`, ...), plus `server_status` and `set_server` here.
//!
//! The PC reaches the server through pinohub's own tailnet core (`tunnel/`: a local proxy, so no Tailscale is
//! needed on the PC). The core switched off or missing, it is the OS's network, and so the OS's Tailscale (the
//! connection waits while the core carries the traffic but is not up yet, `link.rs`).
//! Messages for pinohub itself (clips, the test) become notifications. Messages for the other apps go
//! to them when they run, through a local socket or pipe (`handoff.rs`); they send theirs (`up`) back
//! the same way. They are also told there how the server and the tailnet are (`reach.rs`).

mod clips;
pub(crate) mod clipsync;
mod handoff;
mod link;
mod messages;
mod protocol;
mod reach;

pub use clips::*;
pub(crate) use link::device_name;
pub use link::ServerLink;
pub(crate) use protocol::normalize_server;

use crate::data::store;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, State};

/// The state of the connection, as the screen reads it (native.ts `ServerStatus`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct ServerStatus {
    /// Empty: no server set.
    pub url: String,
    /// `off` (no server), `connecting` (also while waiting to try again), `connected`.
    pub state: &'static str,
    /// The user's login name on the server, once connected.
    pub login: String,
    /// Why the last try failed.
    pub error: String,
}

#[tauri::command]
pub fn server_status(link: State<'_, ServerLink>) -> ServerStatus {
    link.status()
}

/// Saves the server's address (as typed; normalized) and connects to it. Resolves `{ url }`.
#[tauri::command]
pub fn set_server(link: State<'_, ServerLink>, url: String) -> Result<Value, String> {
    let url = protocol::normalize_server(&url)
        .ok_or("アドレスが正しくありません（例: http://サーバー:8100）")?;
    store::set_server_url(&url)?;
    link.set_url(url.clone());
    Ok(json!({ "url": url }))
}

/// Asks the server for a test message; it comes back as a notification.
#[tauri::command]
pub async fn server_test(link: State<'_, ServerLink>) -> Result<(), String> {
    link.post_empty("test").await
}

/// Whether pinohub starts (in the tray) when the user logs in.
#[tauri::command]
pub fn autostart_enabled(app: AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
pub fn set_autostart(app: AppHandle, value: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let launcher = app.autolaunch();
    let done = if value {
        launcher.enable()
    } else {
        launcher.disable()
    };
    done.map_err(|e| e.to_string())?;
    // Kept in the config file too (`autostart.rs`)
    store::set_autostart_wanted(value)
}
