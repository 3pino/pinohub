//! adb: the way to the device over USB. The PC starts the display screen with `am start` and reaches it with
//! `adb reverse`. Pinohub uses its own copy of adb.
//!
//! - Windows: on its own server port, so that the adb of an Android Studio (another version, on 5037) is neither
//!   restarted nor stopped by it.
//! - Linux: a device's USB interface is opened by one server only, so the usual server (5037) is shared and is never
//!   stopped by Pinohub.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tauri_kit::session_end;

/// adb's server port for Pinohub on Windows (the usual one is 5037).
#[cfg(windows)]
const SERVER_PORT: &str = "5038";

/// What a command of adb may take. adb's server can stop answering (it did, after the USB connection of the device
/// broke): a command that waits for it waits for ever, so every command has a limit.
const LIMIT: Duration = Duration::from_secs(10);
/// `devices` may start the server first.
const LIMIT_DEVICES: Duration = Duration::from_secs(20);
/// Taking a forward away is for the end: it must not hold it back.
const LIMIT_CLEANUP: Duration = Duration::from_secs(4);

/// What `run` says when the limit passed.
pub const NOT_ANSWERING: &str = "adb が応答しません";

pub const ACTIVITY: &str = "dev.pinohub.app/dev.pinohub.hub.display.DisplayActivity";

/// What takes the PC's word that the device may be the extra screen (it posts the notification).
pub const OFFER_RECEIVER: &str = "dev.pinohub.app/dev.pinohub.hub.display.OfferReceiver";

/// The screen of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    /// Its pixels, as it is held now: width and height are turned with the device.
    pub size: (u32, u32),
    /// The fastest rate it shows; none when it does not say.
    pub hz: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    /// `device` is ready; `unauthorized` waits for the allowance on the device.
    pub state: String,
    pub model: String,
}

impl Device {
    pub fn name(&self) -> String {
        if self.model.is_empty() {
            self.serial.clone()
        } else {
            self.model.replace('_', " ")
        }
    }
}

#[derive(Clone)]
pub struct Adb {
    exe: PathBuf,
}

impl Adb {
    pub fn new(exe: &Path) -> Self {
        Self {
            exe: exe.to_path_buf(),
        }
    }

    fn command(&self) -> Command {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut command = Command::new(&self.exe);
            command.env("ANDROID_ADB_SERVER_PORT", SERVER_PORT);
            command.creation_flags(super::CREATE_NO_WINDOW);
            command
        }
        #[cfg(not(windows))]
        {
            Command::new(&self.exe)
        }
    }

    /// Runs adb; what it said (stdout, then stderr) when it succeeded.
    pub fn run(&self, args: &[&str]) -> Result<String, String> {
        self.run_within(args, LIMIT)
    }

    /// [run], with the time it may take. When it takes longer the command is ended, and so is adb's server (it does
    /// not answer): the next command starts a new one.
    pub fn run_within(&self, args: &[&str], limit: Duration) -> Result<String, String> {
        let mut command = self.command();
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child =
            session_end::spawn(&mut command).map_err(|e| format!("adb を実行できません（{e}）"))?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let deadline = Instant::now() + limit;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    self.end_server_process();
                    return Err(NOT_ANSWERING.to_string());
                }
                Err(e) => return Err(format!("adb を実行できません（{e}）")),
            }
        };
        // What the pipes hold is there when adb has ended; a server that was started by it may keep them open
        let wait = Duration::from_secs(3);
        let mut said = stdout.recv_timeout(wait).unwrap_or_default();
        said.push_str(&stderr.recv_timeout(wait).unwrap_or_default());
        if status.success() {
            Ok(said)
        } else {
            Err(said.trim().to_string())
        }
    }

    /// The devices on USB.
    pub fn devices(&self) -> Result<Vec<Device>, String> {
        self.run_within(&["devices", "-l"], LIMIT_DEVICES)
            .map(|said| parse_devices(&said))
    }

    /// The device's screen. What `dumpsys display` does not say of its size, `wm size` does (the device's own way
    /// up).
    pub fn screen(&self, serial: &str) -> Result<Screen, String> {
        let said = self
            .run(&["-s", serial, "shell", "dumpsys", "display"])
            .unwrap_or_default();
        let hz = parse_fastest_hz(&said);
        if let Some(size) = parse_held_size(&said) {
            return Ok(Screen { size, hz });
        }
        let said = self.run(&["-s", serial, "shell", "wm", "size"])?;
        parse_size(&said)
            .map(|size| Screen { size, hz })
            .ok_or_else(|| "デバイスの画面の大きさを取得できません".to_string())
    }

    /// The fastest rate of the screen of the device that is ready; none when there is none or it does not say.
    pub fn fastest_hz(&self) -> Option<u32> {
        let devices = self.devices().ok()?;
        let device = devices.into_iter().find(|d| d.state == "device")?;
        let said = self.run(&["-s", &device.serial, "shell", "dumpsys", "display"]);
        parse_fastest_hz(&said.ok()?)
    }

    /// Turns the device's screen on. It must be on to have the way up it is held in.
    pub fn wake(&self, serial: &str) {
        let _ = self.run(&["-s", serial, "shell", "input", "keyevent", "KEYCODE_WAKEUP"]);
    }

    /// The device's `127.0.0.1:port` is this PC's `127.0.0.1:port`.
    pub fn reverse(&self, serial: &str, port: u16) -> Result<(), String> {
        let spec = format!("tcp:{port}");
        self.run(&["-s", serial, "reverse", &spec, &spec])
            .map(|_| ())
    }

    pub fn remove_reverse(&self, serial: &str, port: u16) {
        let spec = format!("tcp:{port}");
        let _ = self.run_within(&["-s", serial, "reverse", "--remove", &spec], LIMIT_CLEANUP);
    }

    /// Offers the device the extra screen: [port] of this PC is reachable on the device (`adb reverse`), and Pinohub
    /// there is told so (it keeps the line to this port, and posts a notification when [notify]).
    pub fn offer(&self, serial: &str, port: u16, notify: bool) -> Result<(), String> {
        self.reverse(serial, port)?;
        let port = port.to_string();
        let said = self.run(&[
            "-s",
            serial,
            "shell",
            "am",
            "broadcast",
            "--include-stopped-packages",
            "-n",
            OFFER_RECEIVER,
            "--ei",
            "control",
            &port,
            "--ez",
            "notify",
            if notify { "true" } else { "false" },
        ])?;
        if said.contains("Error") || said.contains("Exception") || said.contains("Denial") {
            return Err(said.trim().to_string());
        }
        Ok(())
    }

    /// Wakes the device and opens the display screen, which connects to [port].
    pub fn start_screen(&self, serial: &str, port: u16) -> Result<(), String> {
        self.wake(serial);
        let port = port.to_string();
        // `am start` ends well even when it did not start anything, and says a stack trace when it fails
        let said = match self.run(&[
            "-s", serial, "shell", "am", "start", "-n", ACTIVITY, "--ei", "port", &port,
        ]) {
            Ok(said) | Err(said) => said,
        };
        if said.contains("Error") || said.contains("Exception") || said.contains("Denial") {
            super::log::line(&format!("am start: {said}"));
            return Err("デバイスの Pinohub を開けません".to_string());
        }
        Ok(())
    }

    /// Ends adb's server (Pinohub's own, on Windows). A server that does not answer `kill-server` is ended as a
    /// process. On Linux the server is others' too, and stays.
    pub fn kill_server(&self) {
        if cfg!(windows) && self.run_within(&["kill-server"], LIMIT_CLEANUP).is_err() {
            self.end_server_process();
        }
    }

    /// Ends the processes of this adb (the path is the same), which is its server and what it started. The adb of
    /// another program (Android Studio's, with another path) stays.
    fn end_server_process(&self) {
        end_processes_of(&self.exe);
    }
}

/// What a pipe holds when it ends, sent once; read on a thread of its own so that a long output does not fill the pipe
/// while the command is waited for.
fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> mpsc::Receiver<String> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        let _ = send.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receive
}

/// Whether the paths name the same file (Windows does not tell the cases of letters apart).
fn same_path(a: &str, b: &Path) -> bool {
    let clean = |text: &str| {
        text.trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .to_lowercase()
    };
    clean(a) == clean(&b.to_string_lossy())
}

#[cfg(windows)]
fn end_processes_of(exe: &Path) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };
    // SAFETY: the snapshot and the process handles are closed; the buffers are as large as they are said to be
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let name_end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..name_end]);
            if name.eq_ignore_ascii_case("adb.exe") {
                let process = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
                    0,
                    entry.th32ProcessID,
                );
                if !process.is_null() {
                    let mut buffer = [0u16; 1024];
                    let mut length = buffer.len() as u32;
                    if QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) != 0
                        && same_path(&String::from_utf16_lossy(&buffer[..length as usize]), exe)
                    {
                        TerminateProcess(process, 1);
                    }
                    CloseHandle(process);
                }
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
}

/// On Linux the server is others' too: nothing of it is ended.
#[cfg(not(windows))]
fn end_processes_of(_exe: &Path) {}

/// Whether a device is on the network (`192.168.0.5:5555`, `adb-XXXX._adb-tls-connect._tcp`) or an emulator.
fn is_virtual_or_network(serial: &str) -> bool {
    serial.contains(':') || serial.starts_with("emulator-") || serial.contains("._adb-tls-")
}

/// `adb devices -l`: a row for each device. Only the ones on USB. A row says `usb:` only sometimes (not when adb
/// runs in a session without the USB path), so what is not on the network and not an emulator is on USB too.
pub fn parse_devices(said: &str) -> Vec<Device> {
    said.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let serial = words.next()?;
            let state = words.next()?;
            if serial == "List" || serial == "*" {
                return None;
            }
            let rest: Vec<&str> = words.collect();
            if !rest.iter().any(|w| w.starts_with("usb:")) && is_virtual_or_network(serial) {
                return None;
            }
            let model = rest
                .iter()
                .find_map(|w| w.strip_prefix("model:"))
                .unwrap_or("");
            Some(Device {
                serial: serial.to_string(),
                state: state.to_string(),
                model: model.to_string(),
            })
        })
        .collect()
}

/// `wm size`: `Physical size: 1600x2560`, and `Override size: ...` after it when the size was changed (that one
/// is what the screen shows).
pub fn parse_size(said: &str) -> Option<(u32, u32)> {
    let find = |label: &str| -> Option<(u32, u32)> {
        said.lines().find_map(|line| {
            let value = line.trim().strip_prefix(label)?.trim();
            let (w, h) = value.split_once('x')?;
            Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
        })
    };
    find("Override size:").or_else(|| find("Physical size:"))
}

/// `dumpsys display`: the size in `mOverrideDisplayInfo` (`... real 3040 x 1904, ...`) is the one that is turned with
/// the device; `mBaseDisplayInfo` is the device's own way up. This is how the one device that was looked at says
/// it; where there is no such line the caller asks `wm size`.
pub fn parse_held_size(said: &str) -> Option<(u32, u32)> {
    let find = |label: &str| -> Option<(u32, u32)> {
        let line = said.lines().find(|l| l.trim_start().starts_with(label))?;
        let rest = &line[line.find("real ")? + 5..];
        let (w, rest) = rest.split_once(" x ")?;
        let h: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let (w, h): (u32, u32) = (w.trim().parse().ok()?, h.parse().ok()?);
        (w > 0 && h > 0).then_some((w, h))
    };
    find("mOverrideDisplayInfo=").or_else(|| find("mBaseDisplayInfo="))
}

/// The fastest rate (Hz) of the modes that `dumpsys display` lists for the built-in screen (the first
/// `mBaseDisplayInfo` line: `supportedModes [{id=1, width=…, height=…, fps=120.00001, …}, …]`).
pub fn parse_fastest_hz(said: &str) -> Option<u32> {
    let line = said
        .lines()
        .find(|l| l.trim_start().starts_with("mBaseDisplayInfo="))?;
    let (_, modes) = line.split_once("supportedModes [")?;
    // What comes after the modes is not of them
    let modes = modes
        .split_once("hdrCapabilities")
        .map_or(modes, |(modes, _)| modes);
    modes
        .split("fps=")
        .skip(1)
        .filter_map(|rest| {
            let end = rest
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rest.len());
            rest[..end].parse::<f32>().ok()
        })
        .map(|hz| hz.round() as u32)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_command_says_is_what_run_gives() {
        let said = Adb::new(Path::new("cargo")).run(&["--version"]).unwrap();
        assert!(said.starts_with("cargo "), "{said}");
        // A command that fails gives what it said as the error
        assert!(Adb::new(Path::new("cargo"))
            .run(&["no-such-command-of-cargo"])
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_does_not_end_is_ended_when_its_time_is_over() {
        let start = Instant::now();
        let result = Adb::new(Path::new("sleep")).run_within(&["30"], Duration::from_millis(300));
        assert_eq!(result, Err(NOT_ANSWERING.to_string()));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_path_of_a_process_is_compared_as_windows_does() {
        let exe = Path::new(r"C:\Users\a\AppData\Local\pinohub\display\adb\adb.exe");
        assert!(same_path(
            r"c:\users\A\appdata\local\pinohub\display\adb\ADB.exe",
            exe
        ));
        assert!(same_path(
            r"\\?\C:\Users\a\AppData\Local\pinohub\display\adb\adb.exe",
            exe
        ));
        assert!(!same_path(r"C:\Android\platform-tools\adb.exe", exe));
    }

    #[test]
    fn reads_the_size_the_device_is_held_in() {
        let said = "  mBaseDisplayInfo=DisplayInfo{\"Built-in\", displayId 0, real 1904 x 3040, largest app 1904 x 3040, rotation 0}\n  mOverrideDisplayInfo=DisplayInfo{\"Built-in\", displayId 0, real 3040 x 1904, largest app 3040 x 3040, rotation 1}\n";
        assert_eq!(parse_held_size(said), Some((3040, 1904)));
        // Without an override line the device's own way up
        let base_only = "  mBaseDisplayInfo=DisplayInfo{\"Built-in\", real 1080 x 2424, rotation 0}\n  mOverrideDisplayInfo=null\n";
        assert_eq!(parse_held_size(base_only), Some((1080, 2424)));
        assert_eq!(parse_held_size("error: closed"), None);
    }

    #[test]
    fn reads_the_fastest_rate_of_the_screen() {
        let said = "  mBaseDisplayInfo=DisplayInfo{\"Built-in\", real 1904 x 3040, renderFrameRate 60.0, defaultMode 1, supportedModes [{id=1, width=1904, height=3040, fps=60.000004, vsync=60.000004, alternativeRefreshRates=[120.00001]}, {id=2, width=1904, height=3040, fps=120.00001, vsync=120.00001}, {id=3, width=1904, height=3040, fps=165.0}], hdrCapabilities null, rotation 0}\n";
        assert_eq!(parse_fastest_hz(said), Some(165));
        let slow = "  mBaseDisplayInfo=DisplayInfo{\"Built-in\", real 1200 x 2000, supportedModes [{id=1, width=1200, height=2000, fps=59.95}], rotation 0}\n";
        assert_eq!(parse_fastest_hz(slow), Some(60));
        assert_eq!(parse_fastest_hz("  mBaseDisplayInfo=null\n"), None);
        assert_eq!(parse_fastest_hz("error: closed"), None);
    }

    #[test]
    fn lists_the_devices_on_usb_only() {
        let said = "List of devices attached\n\
            R5CT1234ABC            device usb:1-2 product:gta9p model:SM_X210 device:gta9p transport_id:1\n\
            0123456789ABCDEF       unauthorized usb:1-4 transport_id:2\n\
            192.168.0.5:5555       device product:x model:Pixel_9 device:x transport_id:3\n\
            emulator-5554          device product:sdk model:sdk_gphone transport_id:4\n\n";
        let devices = parse_devices(said);
        assert_eq!(
            devices,
            vec![
                Device {
                    serial: "R5CT1234ABC".into(),
                    state: "device".into(),
                    model: "SM_X210".into()
                },
                Device {
                    serial: "0123456789ABCDEF".into(),
                    state: "unauthorized".into(),
                    model: "".into()
                },
            ]
        );
        assert_eq!(devices[0].name(), "SM X210");
        assert_eq!(devices[1].name(), "0123456789ABCDEF");
    }

    #[test]
    fn a_device_without_the_usb_word_is_on_usb_unless_it_is_on_the_network() {
        let said = "List of devices attached\n\
            5B291JEBF34247         device product:tegu model:Pixel_9a device:tegu transport_id:4\n\
            192.168.0.5:5555       device product:x model:Pixel_9 device:x transport_id:3\n\
            adb-5B291JEBF34247-abcdef._adb-tls-connect._tcp device product:tegu model:Pixel_9a transport_id:5\n\
            emulator-5554          device product:sdk model:sdk_gphone transport_id:4\n";
        let devices = parse_devices(said);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].serial, "5B291JEBF34247");
        assert_eq!(devices[0].name(), "Pixel 9a");
    }

    #[test]
    fn the_daemon_lines_are_not_devices() {
        let said = "* daemon not running; starting now at tcp:5038\n* daemon started successfully\nList of devices attached\n";
        assert!(parse_devices(said).is_empty());
    }

    #[test]
    fn reads_the_screen_size() {
        assert_eq!(parse_size("Physical size: 1600x2560\n"), Some((1600, 2560)));
        assert_eq!(
            parse_size("Physical size: 1080x2400\nOverride size: 720x1600\n"),
            Some((720, 1600))
        );
        assert_eq!(parse_size("error: closed"), None);
    }
}
