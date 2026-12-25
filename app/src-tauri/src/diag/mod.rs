//! The diagnostic log (設定 → アプリについて → 診断ログ; development/diagnostics.md). tauri-kit's `tauri-plugin-diag`
//! keeps `app.log`, builds the report, and saves, shares, copies and sends it. This is what Pinohub gives to it: a
//! PC's part (`pc.rs`), Android's (`android.rs`, which asks the core's process), and what is masked (`mask.rs`).

#[cfg(target_os = "android")]
mod android;
mod mask;
#[cfg(any(windows, target_os = "linux"))]
mod pc;

#[cfg(any(windows, target_os = "linux"))]
use std::sync::{Mutex, OnceLock};
use tauri::Wry;
use tauri_plugin_diag::DiagConfig;
#[cfg(any(windows, target_os = "linux"))]
use tauri_plugin_diag::{DiagHandle, Level};

/// The end of `app.log` the report takes: the rest of its 384 KiB is for the other logs.
const APP_LOG_BYTES: usize = 64 * 1024;

pub fn config() -> DiagConfig<Wry> {
    let config = DiagConfig::new("pinohub", "Pinohub", env!("CARGO_PKG_VERSION"))
        .log_excerpt_bytes(APP_LOG_BYTES)
        .write_filter(|_, scope, message| Some((scope.to_owned(), masked(message))));
    #[cfg(any(windows, target_os = "linux"))]
    let config = pc::hooks(config);
    #[cfg(target_os = "android")]
    let config = android::hooks(config);
    config
}

/// The secrets a PC's pinohub has used in this run (the auth key, the core's API secret).
#[cfg(any(windows, target_os = "linux"))]
static SECRETS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Keeps `value` out of the logs and the report from now on.
#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn remember_secret(value: &str) {
    let mut secrets = SECRETS.lock().unwrap_or_else(|e| e.into_inner());
    if !value.is_empty() && !secrets.iter().any(|s| s == value) {
        secrets.push(value.to_owned());
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn secrets() -> Vec<String> {
    SECRETS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn masked(text: &str) -> String {
    #[cfg(any(windows, target_os = "linux"))]
    let secrets = secrets();
    // Android: the secrets are the core's, which masks its own lines
    #[cfg(not(any(windows, target_os = "linux")))]
    let secrets: Vec<String> = Vec::new();
    mask::mask(text, &secrets)
}

/// Where [`log`] writes to, once the plugin is there.
#[cfg(any(windows, target_os = "linux"))]
static HANDLE: OnceLock<DiagHandle> = OnceLock::new();

#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn start_log(handle: DiagHandle) {
    let _ = HANDLE.set(handle);
}

/// A line of a PC's Pinohub in `app.log` (and on the standard error). Never clip contents or names of sent files.
#[cfg(any(windows, target_os = "linux"))]
fn log(level: Level, scope: &str, message: &str) {
    let message = masked(message);
    eprintln!("pinohub: {message}");
    if let Some(handle) = HANDLE.get() {
        handle.log(level, scope, &message);
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn info(scope: &str, message: &str) {
    log(Level::Info, scope, message);
}

#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn warn(scope: &str, message: &str) {
    log(Level::Warn, scope, message);
}
