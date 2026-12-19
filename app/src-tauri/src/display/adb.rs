//! adb: the way to the device over USB. The PC starts the display screen with `am start` and reaches it with
//! `adb reverse`. Pinohub uses its own copy of adb on its own server port, so that the adb of an Android Studio
//! (another version, on 5037) is neither restarted nor stopped by it.

use std::path::{Path, PathBuf};
use std::process::Command;

/// adb's server port for Pinohub (the usual one is 5037).
const SERVER_PORT: &str = "5038";

pub const ACTIVITY: &str = "dev.pinohub.app/dev.pinohub.hub.display.DisplayActivity";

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
        let mut command = Command::new(&self.exe);
        command.env("ANDROID_ADB_SERVER_PORT", SERVER_PORT);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(super::CREATE_NO_WINDOW);
        }
        command
    }

    /// Runs adb; what it said (stdout, then stderr) when it succeeded.
    pub fn run(&self, args: &[&str]) -> Result<String, String> {
        let out = self
            .command()
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("adb を実行できません（{e}）"))?;
        let mut said = String::from_utf8_lossy(&out.stdout).into_owned();
        said.push_str(&String::from_utf8_lossy(&out.stderr));
        if out.status.success() {
            Ok(said)
        } else {
            Err(said.trim().to_string())
        }
    }

    /// The devices on USB.
    pub fn devices(&self) -> Result<Vec<Device>, String> {
        self.run(&["devices", "-l"])
            .map(|said| parse_devices(&said))
    }

    /// The pixels of the device's screen, as it is held now: width and height are turned with the device.
    /// What `dumpsys display` does not say, `wm size` does (the device's own way up).
    pub fn screen_size(&self, serial: &str) -> Result<(u32, u32), String> {
        if let Ok(said) = self.run(&["-s", serial, "shell", "dumpsys", "display"]) {
            if let Some(size) = parse_held_size(&said) {
                return Ok(size);
            }
        }
        let said = self.run(&["-s", serial, "shell", "wm", "size"])?;
        parse_size(&said).ok_or_else(|| "デバイスの画面の大きさを取得できません".to_string())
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
        let _ = self.run(&["-s", serial, "reverse", "--remove", &spec]);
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
            eprintln!("display: am start: {said}");
            return Err("デバイスの Pinohub を開けません".to_string());
        }
        Ok(())
    }

    /// Ends adb's server (Pinohub's own).
    pub fn kill_server(&self) {
        let _ = self.run(&["kill-server"]);
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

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
