//! What Pinohub gives to tauri-kit's `tauri-plugin-diag` (development/diagnostics.md).

#[cfg(target_os = "android")]
mod android;
mod mask;
#[cfg(any(windows, target_os = "linux"))]
mod pc;
#[cfg(any(windows, target_os = "linux"))]
pub use pc::os_version;

#[cfg(any(windows, target_os = "linux"))]
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex, OnceLock,
};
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

#[cfg(any(windows, target_os = "linux"))]
static CONTROL_URLS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What is under a control server's URL can be a sign-in link.
#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn remember_control_url(url: &str) {
    let mut urls = CONTROL_URLS.lock().unwrap_or_else(|e| e.into_inner());
    if !url.is_empty() && !urls.iter().any(|u| u == url) {
        urls.push(url.to_owned());
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn control_urls() -> Vec<String> {
    CONTROL_URLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn masked(text: &str) -> String {
    #[cfg(any(windows, target_os = "linux"))]
    let (secrets, control_urls) = (secrets(), control_urls());
    // Android: the secrets and the control server are the core's, which masks its own lines
    #[cfg(not(any(windows, target_os = "linux")))]
    let (secrets, control_urls): (Vec<String>, Vec<String>) = Default::default();
    mask::mask(text, &secrets, &control_urls)
}

#[cfg(any(windows, target_os = "linux"))]
static HANDLE: OnceLock<DiagHandle> = OnceLock::new();

#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn start_log(handle: DiagHandle) {
    let _ = HANDLE.set(handle);
}

/// Never clip contents or names of sent files.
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

/// Android: for the sync, which runs in its own process (`:sync`).
#[cfg(target_os = "android")]
pub(crate) fn info(scope: &str, message: &str) {
    crate::sync::android::log(false, scope, &masked(message));
}

#[cfg(target_os = "android")]
pub(crate) fn warn(scope: &str, message: &str) {
    crate::sync::android::log(true, scope, &masked(message));
}

#[cfg(any(windows, target_os = "linux"))]
fn numbered(message: &str) -> String {
    static CHANGES: AtomicU64 = AtomicU64::new(0);
    format!("{message} #{}", CHANGES.fetch_add(1, Ordering::Relaxed) + 1)
}

/// [`info`] for a change of state (connected or lost, the core started or stopped): numbered, because the log thins
/// out a line it has just written, and a second connection would then not show.
#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn info_change(scope: &str, message: &str) {
    info(scope, &numbered(message));
}

#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn warn_change(scope: &str, message: &str) {
    warn(scope, &numbered(message));
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;
    use std::time::Instant;
    use tauri_plugin_diag::writer::{LogRateLimiter, RateDecision};
    use tauri_plugin_diag::RateLimitConfig;

    #[test]
    fn every_change_of_state_is_written() {
        let now = Instant::now();
        let mut limiter = LogRateLimiter::new(RateLimitConfig::default(), now);
        let mut written = |line: &str| {
            matches!(
                limiter.check(Level::Info, "server", line, now),
                RateDecision::Emit { .. }
            )
        };
        for _ in 0..3 {
            assert!(written(&numbered("connected as someone")));
        }
        // Without the number the log thins it out
        assert!(written("the same line"));
        assert!(!written("the same line"));
    }
}
