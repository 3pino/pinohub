//! A short record of what the display does, for when it does not do what it should:
//! `~/.3pino-works/pinohub/app/logs/display.log` (development/data.md). When the file passes 200 KB it becomes
//! `display.prev.log` (the one before is dropped).

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_BYTES: u64 = 200 * 1024;

static WRITING: Mutex<()> = Mutex::new(());

pub fn path() -> Option<PathBuf> {
    crate::data::layout().map(|l| l.display_log())
}

/// Adds a line (and prints it to the standard error). Nothing here may fail the display.
pub fn line(text: &str) {
    eprintln!("display: {text}");
    let Some(path) = path() else { return };
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, path.with_file_name("display.prev.log"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{} {}", stamp(), text.replace('\n', " | "));
    }
}

/// The local time now: `2026-12-21 14:36:55.255` (another OS: seconds since 1970).
#[cfg(windows)]
pub fn stamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime fills the structure it is given
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

#[cfg(not(windows))]
pub fn stamp() -> String {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", since.as_secs(), since.subsec_millis())
}
