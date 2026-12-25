//! A PC's report (Home → 診断 → レポート; Android's is the Kotlin plugin's `Report.kt`): one text with what is
//! needed to see why something went wrong, copied to the clipboard and saved to `Downloads/pinohub/`.
//!
//! - the app and the OS
//! - the tailnet and the server, as the screen has them
//! - the extra screen (`display/diagnose.rs`): its state, Windows' word about the graphics, the kernel's dumps of a
//!   frozen screen, the virtual driver's log and `display.log`
//! - the core's logs

use crate::display::{self, Display};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

/// How far the report is (native.ts `ReportProgress`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Progress {
    running: bool,
    done: u32,
    total: u32,
    percent: u32,
    label: String,
}

static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);
/// The last report saved, for `open_saved`.
static SAVED: Mutex<Option<PathBuf>> = Mutex::new(None);

const STEPS: u32 = 4;

fn advance(done: u32, label: &str) {
    if let Ok(mut p) = PROGRESS.lock() {
        *p = Some(Progress {
            running: true,
            done,
            total: STEPS,
            percent: done * 100 / STEPS,
            label: label.to_string(),
        });
    }
}

fn section(out: &mut String, title: &str) {
    out.push_str(&format!("\n===== {title} =====\n"));
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|e| format!("failed: {e}"))
}

/// The OS's name and version, in one line.
fn os() -> String {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ver = std::process::Command::new("cmd.exe")
            .args(["/c", "ver"])
            .creation_flags(display::CREATE_NO_WINDOW)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        if ver.is_empty() {
            "Windows".to_string()
        } else {
            ver
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                    .map(|v| v.trim_matches('"').to_string())
            })
            .unwrap_or_else(|| std::env::consts::OS.to_string())
    }
}

fn build(app: &AppHandle) -> String {
    let mut out = format!("pinohub report (PC) {}\n", display::log::stamp());

    advance(0, "アプリの状態を読んでいます");
    section(&mut out, "app");
    out.push_str(&format!(
        "version: {}\nOS: {}\ndata: {}\n",
        env!("CARGO_PKG_VERSION"),
        os(),
        crate::data::layout().map_or_else(|| "(none)".into(), |l| l.describe())
    ));

    section(&mut out, "tailnet");
    match app.try_state::<crate::tunnel::Tunnel>() {
        Some(tunnel) => out.push_str(&json(&tunnel.status())),
        None => out.push_str("not started"),
    }
    out.push('\n');

    advance(1, "サーバーの状態を読んでいます");
    section(&mut out, "server");
    match app.try_state::<crate::server::ServerLink>() {
        Some(link) => out.push_str(&json(&link.status())),
        None => out.push_str("not started"),
    }
    out.push('\n');

    advance(2, "拡張画面の状態とログを集めています");
    section(&mut out, "extra screen");
    match app.try_state::<Display>() {
        Some(state) => display::diagnose::report(state.inner(), &mut out),
        None => out.push_str("not started\n"),
    }

    advance(3, "ログを集めています");
    for (title, path) in crate::tunnel::log_files() {
        section(&mut out, title);
        out.push_str(&display::diagnose::tail(&path, 24 * 1024).unwrap_or_default());
        out.push('\n');
    }
    out
}

/// `2026-12-21 14:36:55.255` → `20261221_143655`.
fn file_stamp(stamp: &str) -> String {
    let digits: String = stamp.chars().filter(char::is_ascii_digit).collect();
    if digits.len() >= 14 {
        format!("{}_{}", &digits[..8], &digits[8..14])
    } else {
        digits
    }
}

#[derive(Serialize)]
pub struct Saved {
    path: Option<String>,
    length: usize,
}

/// Builds the report, copies it and saves it to `Downloads/pinohub/report_<date>_<time>.txt`.
#[tauri::command]
pub async fn copy_report(app: AppHandle) -> Result<Saved, String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let made = {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || build(&app)).await
    };
    if let Ok(mut p) = PROGRESS.lock() {
        *p = None;
    }
    let text = made.map_err(|e| e.to_string())?;
    let path = dirs::download_dir().map(|d| {
        d.join("pinohub")
            .join(format!("report_{}.txt", file_stamp(&display::log::stamp())))
    });
    let saved = path.filter(|path| {
        path.parent()
            .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
            && std::fs::write(path, &text).is_ok()
    });
    if let Ok(mut last) = SAVED.lock() {
        *last = saved.clone();
    }
    app.clipboard()
        .write_text(text.clone())
        .map_err(|e| format!("クリップボードに書けません（{e}）"))?;
    Ok(Saved {
        path: saved.map(|p| p.display().to_string()),
        length: text.len(),
    })
}

/// How far the report is. Answers at once, even while `copy_report` runs.
#[tauri::command]
pub fn report_progress() -> Progress {
    PROGRESS
        .lock()
        .ok()
        .and_then(|p| p.clone())
        .unwrap_or_default()
}

#[derive(Serialize)]
pub struct Opened {
    opened: bool,
}

/// Shows the last saved report in the file manager.
#[tauri::command]
pub fn open_saved(app: AppHandle) -> Opened {
    use tauri_plugin_opener::OpenerExt;
    let last = SAVED.lock().ok().and_then(|p| p.clone());
    Opened {
        opened: last.is_some_and(|path| app.opener().reveal_item_in_dir(path).is_ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_named_after_the_time() {
        assert_eq!(file_stamp("2026-12-21 14:36:55.255"), "20261221_143655");
        assert_eq!(file_stamp("1766300000.123"), "1766300000123");
    }
}
