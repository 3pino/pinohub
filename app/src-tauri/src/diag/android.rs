//! Android's part of the diagnostic log. The settings, the server connection and the core's logs belong to the
//! core's process: the hooks ask it through the hub plugin (Kotlin `tunnel/DiagReport.kt`), which masks what it gives.
//! Its sections are added on the Kotlin side (`DiagBridge.kt`).

use tauri::Wry;
use tauri_plugin_diag::{DiagConfig, ExtraLog};
use tauri_plugin_hub::diag as hub;

/// Pinohub's notification channels, for the report's device state.
const CHANNELS: [&str; 4] = [
    "pinohub-service",
    "pinohub-clips",
    "pinohub-display",
    "pinohub-sync",
];

pub fn hooks(config: DiagConfig<Wry>) -> DiagConfig<Wry> {
    config
        .android_process_tag("ui")
        .android_notification_channels(CHANNELS.map(String::from).to_vec())
        .server_url(|ctx| {
            hub::route(ctx.app)
                .ok()
                .map(|route| route.server_url)
                .filter(|url| !url.is_empty())
        })
        .proxy(|ctx| hub::route(ctx.app).ok().and_then(|route| route.proxy_url))
        .device_label(|ctx| hub::route(ctx.app).ok().map(|route| route.device))
        .context(|ctx| {
            Some(hub::context(ctx.app).unwrap_or_else(|e| format!("(read failed: {e})")))
        })
        .extra_logs(|ctx| match hub::logs(ctx.app) {
            Ok(logs) => logs
                .into_iter()
                .map(|log| ExtraLog::Inline {
                    title: log.title,
                    content: log.text,
                    max_bytes: None,
                })
                .collect(),
            Err(e) => vec![ExtraLog::Inline {
                title: "core logs".into(),
                content: format!("(read failed: {e})"),
                max_bytes: None,
            }],
        })
        .crash_extra(|ctx| {
            hub::crash(ctx.app).unwrap_or_else(|e| vec![format!("(read failed: {e})")])
        })
        .clear_extra(|ctx| {
            let _ = hub::clear(ctx.app);
        })
}
