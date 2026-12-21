//! The report's part about the extra screen (a PC's report, `report.rs`): what is needed to see why a use failed or
//! the PC froze, without a script on the PC.
//!
//! - the state: the use, the options, the driver, the display devices and the monitors, adb's devices
//! - Windows' word: the display adapters, the tasks On and Off, the System and Application logs (graphics, devices,
//!   crashes of dwm and the like). A freeze of the graphics that was reset (`Win` + `Ctrl` + `Shift` + `B`, or by
//!   Windows) leaves a dump in `LiveKernelReports\WATCHDOG*`: the list of the recent ones says when it froze
//! - the logs: the virtual driver's (its errors and warnings) and `display.log` (with the desktop's watch)
//!
//! Every part is limited in time: a part that does not answer says so, and the report goes on.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

/// The end of a text file, at most `bytes`, from the first whole line.
pub fn tail(path: &Path, bytes: u64) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let from = len.saturating_sub(bytes);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Some(if from > 0 {
        text.split_once('\n')
            .map(|(_, rest)| rest.to_string())
            .unwrap_or(text)
    } else {
        text
    })
}

/// The lines of the virtual driver's log that say something: not its debug lines, nor what they go on with, nor
/// the settings it reads at each start (some 60 lines that are the same every time).
pub fn driver_lines(log: &str, last: usize) -> Vec<&str> {
    let said_every_start = |l: &str| {
        l.contains("Retrieved from XML")
            || l.ends_with(" is disabled.")
            || l.ends_with(" is enabled.")
            || l.contains("===")
    };
    let kept: Vec<&str> = log
        .lines()
        .filter(|l| l.starts_with('[') && !l.contains("[DEBUG]") && !said_every_start(l))
        .collect();
    kept[kept.len().saturating_sub(last)..].to_vec()
}

/// What a kernel dump's header says: its bug check code and the first parameters. `None` for another file.
pub fn dump_code(header: &[u8]) -> Option<(u32, [u64; 4])> {
    if header.len() < 0x60 || &header[..8] != b"PAGEDU64" {
        return None;
    }
    let word = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
    let code = u32::from_le_bytes(header[0x38..0x3C].try_into().unwrap());
    Some((code, [word(0x40), word(0x48), word(0x50), word(0x58)]))
}

/// How long ago, in words: `35 min`, `5 h 10 min`, `3 d 4 h`.
pub fn ago(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if days > 0 {
        format!("{days} d {hours} h")
    } else if hours > 0 {
        format!("{hours} h {minutes} min")
    } else {
        format!("{minutes} min")
    }
}

/// Runs `work` on a thread of its own, for at most `limit` (it is left to end by itself after).
pub fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.recv_timeout(limit).ok()
}

/// The part of the report. Blocks (some seconds; at most about a minute).
pub fn report(display: &super::Display, out: &mut String) {
    use std::fmt::Write;
    let status = display.status();
    let _ = writeln!(
        out,
        "use: {} {} (progress {}%), joined: {}",
        status.state,
        status.message,
        status.progress,
        if status.joined.is_empty() {
            "-".to_string()
        } else {
            status.joined.join(", ")
        }
    );
    let options = super::options::Options::read();
    let _ = writeln!(out, "options: {}% at {} fps", options.scale, options.fps);
    platform(out);
    let _ = writeln!(out, "\n--- display.log (newest last)");
    match super::log::path() {
        Some(path) => {
            let mut text = String::new();
            let prev = path.with_file_name("display.prev.log");
            let current = tail(&path, 64 * 1024).unwrap_or_default();
            if current.len() < 32 * 1024 {
                text.push_str(&tail(&prev, 32 * 1024).unwrap_or_default());
            }
            text.push_str(&current);
            out.push_str(if text.is_empty() { "(none)\n" } else { &text });
        }
        None => out.push_str("(none)\n"),
    }
}

#[cfg(not(windows))]
fn platform(out: &mut String) {
    out.push_str("this OS has no extra screen yet\n");
}

#[cfg(windows)]
fn platform(out: &mut String) {
    use super::{adb::Adb, tools, vdd};
    use std::fmt::Write;
    let _ = writeln!(
        out,
        "driver and tasks: {}",
        if within(Duration::from_secs(10), vdd::installed).unwrap_or(false) {
            "installed"
        } else {
            "not installed (or not answering)"
        }
    );
    out.push_str("\n--- the desktop now\n");
    match within(Duration::from_secs(5), || {
        (vdd::desktop_state(), vdd::describe_displays())
    }) {
        Some((seen, displays)) => {
            let _ = writeln!(out, "{}", seen.describe());
            out.push_str(&displays);
        }
        None => out.push_str("the desktop does not answer (5 s)\n"),
    }

    out.push_str("\n--- adb (Pinohub's own, port 5038)\n");
    match tools::dir()
        .map(|d| tools::adb_exe(&d))
        .filter(|p| p.is_file())
    {
        Some(exe) => match within(Duration::from_secs(25), move || Adb::new(&exe).devices()) {
            Some(Ok(devices)) if devices.is_empty() => out.push_str("no device\n"),
            Some(Ok(devices)) => {
                for d in devices {
                    let _ = writeln!(out, "{} {} {}", d.serial, d.state, d.model);
                }
            }
            Some(Err(why)) => {
                let _ = writeln!(out, "adb: {why}");
            }
            None => out.push_str("adb does not answer (25 s)\n"),
        },
        None => out.push_str("adb is not taken yet\n"),
    }
    let ffmpeg = tools::dir().map(|d| tools::ffmpeg_exe(&d).is_file());
    let _ = writeln!(
        out,
        "ffmpeg: {}",
        if ffmpeg == Some(true) {
            "taken"
        } else {
            "not taken yet"
        }
    );

    out.push_str(&windows_word());
    out.push_str(&dumps());
    out.push_str(&driver_log());
}

/// What Windows says: the adapters, the tasks, the logs. ASCII only (it goes through `-EncodedCommand`).
#[cfg(windows)]
const WINDOWS_WORD: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
function Short([string]$s) { $s = ($s -replace '\s+', ' ').Trim(); if ($s.Length -gt 300) { $s.Substring(0, 300) + '...' } else { $s } }
function Line($e) { '{0:yyyy-MM-dd HH:mm:ss} {1}/{2}: {3}' -f $e.TimeCreated, $e.ProviderName, $e.Id, (Short $e.Message) }
''
'--- display adapters (PnP)'
Get-PnpDevice -Class Display | ForEach-Object { '{0}  {1}  {2}' -f $_.Status, $_.FriendlyName, $_.InstanceId }
''
'--- the tasks'
foreach ($n in 'Pinohub Display On', 'Pinohub Display Off') {
  $t = Get-ScheduledTask -TaskName $n
  if (-not $t) { "${n}: missing"; continue }
  $i = $t | Get-ScheduledTaskInfo
  $triggers = ($t.Triggers | ForEach-Object { $_.CimClass.CimClassName -replace '^MSFT_Task', '' }) -join ','
  '{0}: last run {1:yyyy-MM-dd HH:mm:ss}, result 0x{2:X}, triggers: {3}' -f $n, $i.LastRunTime, $i.LastTaskResult, $triggers
}
$since = (Get-Date).AddDays(-3)
''
'--- System log, 3 days: graphics, drivers, power and crashes (errors and warnings, newest first)'
Get-WinEvent -FilterHashtable @{ LogName = 'System'; StartTime = $since; Level = 1, 2, 3 } -MaxEvents 1000 |
  Where-Object { $_.ProviderName -match '^Display$|DxgKrnl|Dwm|igfx|nvlddmkm|amdkmdag|amdwddmg|-WER-|Kernel-Power$|WHEA|DriverFrameworks' -or ($_.ProviderName -match 'Kernel-PnP' -and $_.Message -match 'MttVDD|Virtual Display') } |
  Select-Object -First 40 | ForEach-Object { Line $_ }
''
'--- Application log, 3 days: crashes and hangs of dwm, explorer, pinohub, ffmpeg, adb (newest first)'
Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = $since; Id = 1000, 1001, 1002 } -MaxEvents 500 |
  Where-Object { $_.Message -match 'dwm\.exe|explorer\.exe|pinohub|ffmpeg|adb\.exe' } |
  Select-Object -First 20 | ForEach-Object { Line $_ }
"#;

#[cfg(windows)]
fn windows_word() -> String {
    match powershell(WINDOWS_WORD, Duration::from_secs(45)) {
        Ok(text) => text,
        Err(why) => format!("\n--- Windows' logs\n{why}\n"),
    }
}

/// Runs a PowerShell script (ASCII) and gives what it wrote (UTF-8), or why not. Ended after `limit`.
#[cfg(windows)]
fn powershell(script: &str, limit: Duration) -> Result<String, String> {
    use base64::Engine;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let utf16: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
    let mut child = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ])
        .creation_flags(super::CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("PowerShell を実行できません（{e}）"))?;
    let mut stdout = child.stdout.take().ok_or("PowerShell の出力がありません")?;
    let reading = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let said = reading.join().unwrap_or_default();
                return Err(format!(
                    "PowerShell did not end in {} s; what it wrote:\n{}",
                    limit.as_secs(),
                    String::from_utf8_lossy(&said)
                ));
            }
        }
    }
    let said = reading.join().unwrap_or_default();
    let text = String::from_utf8_lossy(&said);
    Ok(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

/// The kernel's dumps of the last two weeks, newest first. `WATCHDOG*` ones come from a freeze of the graphics that
/// was reset.
#[cfg(windows)]
fn dumps() -> String {
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("LiveKernelReports");
    let mut out = String::from(
        "\n--- kernel dumps, 14 days (LiveKernelReports; WATCHDOG*: the graphics froze and were reset)\n",
    );
    let mut files = Vec::new();
    let mut folders = vec![root.clone()];
    match std::fs::read_dir(&root) {
        Ok(entries) => folders.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir())),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            out.push_str(
                "for administrators only (the desktop's watch in display.log says when it froze)\n",
            );
            return out;
        }
        Err(e) => {
            out.push_str(&format!("cannot read {}: {e}\n", root.display()));
            return out;
        }
    }
    let now = std::time::SystemTime::now();
    for folder in folders {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_none_or(|e| !e.eq_ignore_ascii_case("dmp"))
            {
                continue;
            }
            let Some(age) = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
            else {
                continue;
            };
            if age > Duration::from_secs(14 * 86_400) {
                continue;
            }
            let mut header = [0u8; 0x60];
            let code = std::fs::File::open(&path)
                .and_then(|mut f| f.read_exact(&mut header))
                .ok()
                .and_then(|_| dump_code(&header));
            files.push((age, path, code));
        }
    }
    if files.is_empty() {
        out.push_str("none\n");
    }
    files.sort_by_key(|(age, _, _)| *age);
    for (age, path, code) in files.into_iter().take(20) {
        let name = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .display()
            .to_string();
        let code = match code {
            Some((code, p)) => format!(
                "code 0x{code:X} ({:X}, {:X}, {:X}, {:X})",
                p[0], p[1], p[2], p[3]
            ),
            None => "unreadable".to_string(),
        };
        out.push_str(&format!("{} ago  {name}  {code}\n", ago(age)));
    }
    out
}

/// The virtual driver's own log (`C:\VirtualDisplayDriver\Logs`): its errors, warnings and steps, without the debug
/// lines.
#[cfg(windows)]
fn driver_log() -> String {
    let mut out =
        String::from("\n--- the virtual driver's log (not its debug lines; newest last)\n");
    let dir = Path::new(r"C:\VirtualDisplayDriver\Logs");
    let mut logs: Vec<_> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("log_"))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect()
        })
        .unwrap_or_default();
    logs.sort();
    let Some((_, newest)) = logs.last() else {
        out.push_str("none\n");
        return out;
    };
    out.push_str(&format!("{}\n", newest.display()));
    let text = tail(newest, 3 * 1024 * 1024).unwrap_or_default();
    for line in driver_lines(&text, 60) {
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driver_log_keeps_what_says_something() {
        let log = "[2026-12-21 14:44:42] [WARNING] DXGI_ERROR_ACCESS_LOST detected.\n\
                   [2026-12-21 14:44:42] [DEBUG] Unassigning swap chain\n  hSwapChain: 1\n\
                   [2026-12-21 16:32:38] [INFO] HDRPlus is disabled.\n\
                   [2026-12-21 16:32:38] [INFO] CursorMaxX - Retrieved from XML: 128\n\
                   [2026-12-21 16:32:39] [INFO] === VALIDATION SUMMARY ===\n\
                   [2026-12-21 14:44:42] [INFO] Driver Unloaded\n";
        assert_eq!(
            driver_lines(log, 10),
            vec![
                "[2026-12-21 14:44:42] [WARNING] DXGI_ERROR_ACCESS_LOST detected.",
                "[2026-12-21 14:44:42] [INFO] Driver Unloaded"
            ]
        );
        assert_eq!(
            driver_lines(log, 1),
            vec!["[2026-12-21 14:44:42] [INFO] Driver Unloaded"]
        );
    }

    #[test]
    fn a_dump_says_its_code() {
        let mut header = vec![0u8; 0x60];
        header[..8].copy_from_slice(b"PAGEDU64");
        header[0x38..0x3C].copy_from_slice(&0x1A8u32.to_le_bytes());
        header[0x40..0x48].copy_from_slice(&1u64.to_le_bytes());
        assert_eq!(dump_code(&header), Some((0x1A8, [1, 0, 0, 0])));
        assert_eq!(dump_code(b"MDMP"), None);
        header[0] = b'X';
        assert_eq!(dump_code(&header), None);
    }

    #[test]
    fn an_age_reads_short() {
        let m = |n: u64| Duration::from_secs(n * 60);
        assert_eq!(ago(m(35)), "35 min");
        assert_eq!(ago(m(310)), "5 h 10 min");
        assert_eq!(ago(m(3 * 1440 + 4 * 60 + 5)), "3 d 4 h");
    }

    #[test]
    fn the_tail_starts_at_a_whole_line() {
        let dir = std::env::temp_dir().join(format!("pinohub-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.log");
        std::fs::write(&file, "first line\nsecond line\nthird\n").unwrap();
        assert_eq!(
            tail(&file, 1000).unwrap(),
            "first line\nsecond line\nthird\n"
        );
        assert_eq!(tail(&file, 15).unwrap(), "third\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_part_that_does_not_end_in_time_gives_nothing() {
        assert_eq!(within(Duration::from_secs(5), || 7), Some(7));
        assert_eq!(
            within(Duration::from_millis(50), || std::thread::sleep(
                Duration::from_secs(2)
            )),
            None
        );
    }
}
