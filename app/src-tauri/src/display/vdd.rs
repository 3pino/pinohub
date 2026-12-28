//! The extra monitor on Windows: the Virtual Display Driver (MIT, signed; https://github.com/VirtualDrivers/Virtual-Display-Driver).
//!
//! It is a device with a monitor that exists while the device is enabled, and it reads its modes from
//! `C:\VirtualDisplayDriver\vdd_settings.xml`. Pinohub keeps the device disabled, and enables it for a session:
//!
//! - the approval (once, UAC) installs the driver, makes the settings folder writable for the user, and sets up two
//!   scheduled tasks that run as the system: `Pinohub Display On` and `Pinohub Display Off` (enable / disable the
//!   device). The user may only start them. The folder of their script is writable by administrators only.
//! - a session writes the device's mode into the XML, starts On, waits for the driver's pipe, and takes the monitor.
//!
//! The driver is pinned to a version and its SHA-256 (the archive is checked by the script before it installs).

use std::path::PathBuf;

pub const TASK_ON: &str = "Pinohub Display On";
pub const TASK_OFF: &str = "Pinohub Display Off";

const DRIVER_URL: &str = "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/26.12.3/VirtualDisplayDriver-x64.Driver.Only.zip";
const DRIVER_SHA256: &str = "9238068c6288e05445381e7bfb111d71e1a554d44f5f9293d5156d181c83c066";
const NEFCON_URL: &str =
    "https://github.com/nefarius/nefcon/releases/download/v1.14.0/nefcon_v1.14.0.zip";
const NEFCON_SHA256: &str = "a15557da24a9efca203158de3b43b0eaf982db231f0194031f1ed428bc13e669";

const SETTINGS_DIR: &str = r"C:\VirtualDisplayDriver";
const PIPE: &str = r"\\.\pipe\MTTVirtualDisplayPipe";
/// The adapter's name in Windows (what the driver's INF calls the device).
const ADAPTER: &str = "Virtual Display Driver";

/// A mode of the virtual monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub hz: u32,
}

impl Mode {
    /// The same mode turned a quarter: wide when it was tall.
    pub fn turned(self) -> Mode {
        Mode {
            width: self.height,
            height: self.width,
            hz: self.hz,
        }
    }
}

/// `base` (or the mode turned from it) as the way up it is held asks: wide for `landscape`. Both are made of the
/// same sides, so a screen that turns takes the other one, and both are in the driver's settings from the start.
pub fn shaped(base: Mode, landscape: bool) -> Mode {
    if (base.width > base.height) == landscape || base.width == base.height {
        base
    } else {
        base.turned()
    }
}

/// The mode that shows a device's screen (pixels, in the way up the device is held: a portrait screen stays
/// portrait) at `percent` of its size. The long side is at most 2560 before the percent; even numbers; 60 Hz.
pub fn fit_mode(screen: (u32, u32), percent: u32) -> Mode {
    let (w, h) = (u64::from(screen.0.max(2)), u64::from(screen.1.max(2)));
    let long = w.max(h);
    // The scale is `num / den`: the cap on the long side, then the percent
    let (num, den) = if long > 2560 {
        (2560 * u64::from(percent), long * 100)
    } else {
        (u64::from(percent), 100)
    };
    let side = |n: u64| (((n * num / den) as u32) & !1).max(2);
    Mode {
        width: side(w),
        height: side(h),
        hz: 60,
    }
}

fn tag_value(block: &str, tag: &str) -> Option<u32> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    block[start..end].trim().parse().ok()
}

/// Whether the settings list the mode.
pub fn xml_has_mode(xml: &str, mode: Mode) -> bool {
    let Some(start) = xml.find("<resolutions>") else {
        return false;
    };
    let Some(end) = xml[start..].find("</resolutions>") else {
        return false;
    };
    xml[start..start + end]
        .split("<resolution>")
        .skip(1)
        .any(|block| {
            tag_value(block, "width") == Some(mode.width)
                && tag_value(block, "height") == Some(mode.height)
                && tag_value(block, "refresh_rate") == Some(mode.hz)
        })
}

/// The settings with the mode added (as they are when the mode is there already).
pub fn xml_with_mode(xml: &str, mode: Mode) -> Option<String> {
    if xml_has_mode(xml, mode) {
        return Some(xml.to_string());
    }
    let at = xml.find("</resolutions>")?;
    let entry = format!(
        "    <resolution>\n            <width>{}</width>\n            <height>{}</height>\n            <refresh_rate>{}</refresh_rate>\n        </resolution>\n    ",
        mode.width, mode.height, mode.hz
    );
    let mut out = String::with_capacity(xml.len() + entry.len());
    out.push_str(&xml[..at]);
    out.push_str(&entry);
    out.push_str(&xml[at..]);
    Some(out)
}

/// The mode indices of the display paths that stay on the desktop (source, target), renumbered for the modes that
/// they use: the new indices, and which of the old modes are kept, in their new order. `u32::MAX` is no mode.
pub fn renumber_modes(uses: &[(u32, u32)]) -> (Vec<(u32, u32)>, Vec<usize>) {
    let mut kept: Vec<usize> = Vec::new();
    let mut take = |index: u32| -> u32 {
        if index == u32::MAX {
            return index;
        }
        match kept.iter().position(|&k| k == index as usize) {
            Some(at) => at as u32,
            None => {
                kept.push(index as usize);
                (kept.len() - 1) as u32
            }
        }
    };
    let renumbered = uses.iter().map(|&(s, t)| (take(s), take(t))).collect();
    (renumbered, kept)
}

/// A command for the driver's pipe: UTF-16 text.
pub fn pipe_message(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

pub fn program_data_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("Pinohub").join("display"))
}

/// What the tasks run: enable or disable the driver's device. PowerShell, ASCII only.
const DEVICE_SCRIPT: &str = r"param([string]$Action)
$ErrorActionPreference = 'Stop'
$device = Get-PnpDevice | Where-Object { $_.HardwareID -contains 'Root\MttVDD' } | Select-Object -First 1
if (-not $device) { exit 1 }
if ($Action -eq 'on') { Enable-PnpDevice -InstanceId $device.InstanceId -Confirm:$false }
else { Disable-PnpDevice -InstanceId $device.InstanceId -Confirm:$false }
exit 0
";

/// The script of the approval (runs elevated). PowerShell.
pub fn install_script(dir: &std::path::Path) -> String {
    let dir = dir.to_string_lossy().replace('\'', "''");
    let device_script = base64_of(DEVICE_SCRIPT.as_bytes());
    INSTALL_SCRIPT
        .replace("@PROTECT@", crate::tunnel::PROTECT_FOLDER)
        .replace("@DIR@", &dir)
        .replace("@SETTINGS@", SETTINGS_DIR)
        .replace("@DRIVER_URL@", DRIVER_URL)
        .replace("@DRIVER_SHA256@", DRIVER_SHA256)
        .replace("@NEFCON_URL@", NEFCON_URL)
        .replace("@NEFCON_SHA256@", NEFCON_SHA256)
        .replace("@TASK_ON@", TASK_ON)
        .replace("@TASK_OFF@", TASK_OFF)
        .replace("@DEVICE_SCRIPT@", &device_script)
}

const INSTALL_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$log = Join-Path $env:TEMP 'pinohub-setup.log'
Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
$dir = '@DIR@'
$settings = '@SETTINGS@'
$parent = Split-Path -Parent $dir
# What is downloaded is checked and run from a folder that only administrators and the system change
$work = Join-Path $parent ('vdd-' + [Guid]::NewGuid().ToString('N'))
@PROTECT@
try {
  $ProgressPreference = 'SilentlyContinue'
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
  # The tailnet's approval puts its folder in the parent too
  $everyUser = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')
  Set-ProtectedFolder $parent @($everyUser) $false
  Set-ProtectedFolder $work @() $false
  function Get-Checked($url, $hash, $name) {
    $file = Join-Path $work $name
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $file
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $hash.ToUpper()) { throw ('Unexpected file: ' + $name) }
    Expand-Archive -LiteralPath $file -DestinationPath (Join-Path $work ($name -replace '\.zip$', '')) -Force
  }
  Get-Checked '@NEFCON_URL@' '@NEFCON_SHA256@' 'nefcon.zip'
  Get-Checked '@DRIVER_URL@' '@DRIVER_SHA256@' 'driver.zip'
  $driver = Join-Path $work 'driver'
  $inf = Join-Path $driver 'MttVDD.inf'
  $nefcon = Join-Path $work 'nefcon\x64\nefconc.exe'

  # The folder of the scripts: administrators and the system write, the users only read
  $users = '*S-1-5-32-545'
  Set-ProtectedFolder $dir @($everyUser) $true
  # A file that was there keeps its owner: make it anew
  $deviceScript = Join-Path $dir 'device.ps1'
  if (Test-Path -LiteralPath $deviceScript) { Remove-Item -LiteralPath $deviceScript -Force }
  [IO.File]::WriteAllBytes($deviceScript, [Convert]::FromBase64String('@DEVICE_SCRIPT@'))

  # The driver's settings: the user writes the modes of the screen of the device in use
  New-Item -ItemType Directory -Path $settings -Force | Out-Null
  $xml = Join-Path $settings 'vdd_settings.xml'
  if (-not (Test-Path -LiteralPath $xml)) { Copy-Item -LiteralPath (Join-Path $driver 'vdd_settings.xml') -Destination $xml }
  & icacls.exe $settings /grant "${users}:(OI)(CI)M" | Out-Null
  if ($LASTEXITCODE -ne 0) { throw 'icacls (settings)' }

  # The driver's publisher is trusted, so that Windows does not ask at the install
  $signer = (Get-AuthenticodeSignature -FilePath (Join-Path $driver 'MttVDD.cat')).SignerCertificate
  if (-not $signer) { throw 'The driver is not signed' }
  $cer = Join-Path $work 'signer.cer'
  [IO.File]::WriteAllBytes($cer, $signer.Export([Security.Cryptography.X509Certificates.X509ContentType]::Cert))
  Import-Certificate -FilePath $cer -CertStoreLocation 'Cert:\LocalMachine\TrustedPublisher' | Out-Null

  $existing = Get-PnpDevice | Where-Object { $_.HardwareID -contains 'Root\MttVDD' } | Select-Object -First 1
  if ($existing) {
    & pnputil.exe /add-driver $inf /install | Out-Null
  } else {
    & $nefcon install $inf 'Root\MttVDD' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw ('The driver was not installed (' + $LASTEXITCODE + ')') }
  }

  # On and Off run as the system; the users may only start them
  $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
  $principal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
  $set = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::FromMinutes(5)) -MultipleInstances IgnoreNew
  $script = Join-Path $dir 'device.ps1'
  $on = New-ScheduledTaskAction -Execute $powershell -Argument ('-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + $script + '" on')
  $off = New-ScheduledTaskAction -Execute $powershell -Argument ('-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + $script + '" off')
  Register-ScheduledTask -TaskName '@TASK_ON@' -Action $on -Principal $principal -Settings $set -Force | Out-Null
  # Off also runs at every login: a monitor that a session left behind goes away
  Register-ScheduledTask -TaskName '@TASK_OFF@' -Action $off -Principal $principal -Settings $set -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Force | Out-Null
  $service = New-Object -ComObject 'Schedule.Service'
  $service.Connect()
  foreach ($n in @('@TASK_ON@', '@TASK_OFF@')) {
    $service.GetFolder('\').GetTask($n).SetSecurityDescriptor('O:BAD:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;BU)', 16)
  }
  Start-ScheduledTask -TaskName '@TASK_OFF@'
} catch {
  ($_ | Out-String) | Set-Content -LiteralPath $log -Encoding UTF8
  exit 1
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
exit 0
"#;

fn base64_of(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// The virtual monitor, once Windows has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    /// `\\.\DISPLAY5`
    pub name: String,
    /// ddagrab's output: the place among the monitors that are on the desktop.
    pub output_index: usize,
    /// Where it is on the desktop, in pixels.
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

#[cfg(windows)]
pub use platform::*;

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::tunnel::run_elevated;
    use std::time::{Duration, Instant};
    use tauri_kit::session_end;
    use windows_sys::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        SetDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
        SDC_ALLOW_CHANGES, SDC_APPLY, SDC_USE_SUPPLIED_DISPLAY_CONFIG,
    };
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplayMonitors, EnumDisplaySettingsW,
        GetMonitorInfoW, CDS_UPDATEREGISTRY, DEVMODEW, DISPLAY_DEVICEW,
        DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH,
        ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };

    fn run_hidden(program: &str, args: &[&str]) -> Result<bool, String> {
        use std::os::windows::process::CommandExt;
        session_end::status(
            std::process::Command::new(program)
                .args(args)
                .creation_flags(super::super::CREATE_NO_WINDOW)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        )
        .map(|s| s.success())
        .map_err(|e| format!("{program} を実行できません（{e}）"))
    }

    /// Whether the approval has been given (the tasks exist).
    pub fn installed() -> bool {
        run_hidden("schtasks.exe", &["/Query", "/TN", TASK_ON]).unwrap_or(false)
            && run_hidden("schtasks.exe", &["/Query", "/TN", TASK_OFF]).unwrap_or(false)
    }

    /// The approval: installs the driver and the tasks (UAC asks once).
    pub fn install() -> Result<(), String> {
        let dir = program_data_dir().ok_or("ProgramData を取得できません")?;
        run_elevated(&install_script(&dir))?;
        if installed() {
            Ok(())
        } else {
            Err("仮想モニターのドライバーをインストールできません".to_string())
        }
    }

    fn settings_path() -> PathBuf {
        PathBuf::from(SETTINGS_DIR).join("vdd_settings.xml")
    }

    /// Puts the mode in the driver's settings (the user may write them). Whether the settings changed.
    pub fn ensure_mode(mode: Mode) -> Result<bool, String> {
        let path = settings_path();
        let xml = std::fs::read_to_string(&path)
            .map_err(|e| format!("仮想モニターの設定を取得できません（{e}）"))?;
        if xml_has_mode(&xml, mode) {
            return Ok(false);
        }
        let next = xml_with_mode(&xml, mode).ok_or("仮想モニターの設定が壊れています")?;
        std::fs::write(&path, next)
            .map_err(|e| format!("仮想モニターの設定を書けません（{e}）"))?;
        Ok(true)
    }

    /// A command for the driver. It takes one command for each connection.
    pub fn send(command: &str) -> std::io::Result<()> {
        use std::io::Write;
        let mut last = None;
        for _ in 0..10 {
            match std::fs::OpenOptions::new().write(true).open(PIPE) {
                Ok(mut pipe) => {
                    pipe.write_all(&pipe_message(command))?;
                    return Ok(());
                }
                Err(e) => {
                    last = Some(e);
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("pipe")))
    }

    fn wait<T>(limit: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        loop {
            if let Some(found) = check() {
                return Some(found);
            }
            if start.elapsed() > limit {
                return None;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    fn text(wide: &[u16]) -> String {
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end])
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The monitor of the driver, if it is on the desktop.
    pub fn find_monitor() -> Option<Monitor> {
        let mut found: Option<(String, usize)> = None;
        let mut position = 0usize;
        let mut index = 0u32;
        loop {
            // SAFETY: a zeroed DISPLAY_DEVICEW with its size set is what the call wants
            let mut device: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            // SAFETY: `device` is valid for the call
            if unsafe { EnumDisplayDevicesW(std::ptr::null(), index, &mut device, 0) } == 0 {
                break;
            }
            index += 1;
            if device.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == 0 {
                continue;
            }
            if text(&device.DeviceString).contains(ADAPTER) {
                found = Some((text(&device.DeviceName), position));
                break;
            }
            position += 1;
        }
        let (name, output_index) = found?;
        let rect = monitor_rect(&name)?;
        Some(Monitor {
            name,
            output_index,
            left: rect.left,
            top: rect.top,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
        })
    }

    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _dc: HDC,
        _rect: *mut RECT,
        data: isize,
    ) -> i32 {
        // SAFETY: `data` is the list that `monitor_rect` passed
        let list = unsafe { &mut *(data as *mut Vec<(String, RECT)>) };
        // SAFETY: a zeroed MONITORINFOEXW with its size set is what the call wants
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: MONITORINFOEXW starts with a MONITORINFO, as the call allows
        let ok = unsafe {
            GetMonitorInfoW(
                monitor,
                &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
            )
        };
        if ok != 0 {
            list.push((text(&info.szDevice), info.monitorInfo.rcMonitor));
        }
        1
    }

    fn monitor_rect(name: &str) -> Option<RECT> {
        let mut list: Vec<(String, RECT)> = Vec::new();
        // SAFETY: `collect` only writes to the list, which outlives the call
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(collect),
                &mut list as *mut Vec<(String, RECT)> as isize,
            );
        }
        list.into_iter().find(|(n, _)| n == name).map(|(_, r)| r)
    }

    /// Sets the monitor's mode (the registry keeps it for the next time).
    pub fn apply_mode(name: &str, mode: Mode) -> Result<(), String> {
        let device = wide(name);
        // SAFETY: a zeroed DEVMODEW with its size set is what the calls want
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        // SAFETY: `device` ends with 0 and `dm` is valid for the call
        let have = unsafe { EnumDisplaySettingsW(device.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) };
        if have != 0
            && dm.dmPelsWidth == mode.width
            && dm.dmPelsHeight == mode.height
            && dm.dmDisplayFrequency == mode.hz
        {
            return Ok(());
        }
        dm.dmPelsWidth = mode.width;
        dm.dmPelsHeight = mode.height;
        dm.dmDisplayFrequency = mode.hz;
        dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
        // SAFETY: `device` ends with 0 and `dm` is valid for the call
        let result = unsafe {
            ChangeDisplaySettingsExW(
                device.as_ptr(),
                &dm,
                std::ptr::null_mut(),
                CDS_UPDATEREGISTRY,
                std::ptr::null(),
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(format!("仮想モニターの解像度を変更できません（{result}）"))
        }
    }

    /// Windows' own "extend these displays" (`DisplaySwitch /extend`).
    fn extend() {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot").map(PathBuf::from);
        let exe = system
            .map(|s| s.join("System32").join("DisplaySwitch.exe"))
            .unwrap_or_else(|| PathBuf::from("DisplaySwitch.exe"));
        let _ = session_end::status(
            std::process::Command::new(exe)
                .arg("/extend")
                .creation_flags(super::super::CREATE_NO_WINDOW),
        );
    }

    /// The monitor with the mode, ready to be captured. Blocks. The mode turned a quarter is put in the driver's
    /// settings too, so that the monitor can turn with the device without the driver starting again.
    pub fn open(mode: Mode) -> Result<Monitor, String> {
        open_with(mode, &[])
    }

    /// [open], with more modes put in the driver's settings before it starts, to be set later. A driver that runs
    /// already is not asked to read them (the reload takes the monitor away for seconds): they are not there then.
    pub fn open_with(mode: Mode, extra: &[Mode]) -> Result<Monitor, String> {
        for &more in extra {
            ensure_mode(more)?;
        }
        let first = ensure_mode(mode)?;
        let second = ensure_mode(mode.turned())?;
        let changed = first || second;
        let running = find_monitor().is_some();
        if !run_hidden("schtasks.exe", &["/Run", "/TN", TASK_ON])? {
            return Err("仮想モニターを有効にできません".to_string());
        }
        // The driver reads its settings when its device starts, so a device that starts now has the mode. Only a
        // driver that runs already (its monitor is there) is asked to read them again. It is not asked otherwise:
        // the reload ends the driver's process, and the monitor goes away for seconds (a capture of it stops, and
        // the driver has hung for over a minute after it).
        if changed && running {
            super::super::log::line(
                "the monitor was left from before and the modes changed: RELOAD_DRIVER",
            );
            wait(Duration::from_secs(20), || send("RELOAD_DRIVER").ok())
                .ok_or("仮想モニターのドライバーが応答しません")?;
            wait(Duration::from_secs(8), || {
                find_monitor().is_none().then_some(())
            });
        }
        // Windows does not always put the new monitor on the desktop: extend the desktop to it
        let monitor = match wait(Duration::from_secs(5), find_monitor) {
            Some(monitor) => monitor,
            None => {
                super::super::log::line(
                    "the monitor is not on the desktop after 5 s: DisplaySwitch /extend",
                );
                extend();
                wait(Duration::from_secs(20), find_monitor).ok_or("仮想モニターが表示されません")?
            }
        };
        let monitor = set_mode(&monitor.name, mode)?;
        super::super::log::line(&format!(
            "the monitor is {} at {},{} {}x{} (capture output {})",
            monitor.name,
            monitor.left,
            monitor.top,
            monitor.width,
            monitor.height,
            monitor.output_index
        ));
        Ok(monitor)
    }

    /// The monitor of the driver with another mode (the device turned), or a new one when it is gone. Blocks.
    pub fn turn(mode: Mode) -> Result<Monitor, String> {
        match find_monitor() {
            Some(monitor) => set_mode(&monitor.name, mode),
            None => open(mode),
        }
    }

    /// Sets the mode and takes the monitor again, which the mode has changed.
    fn set_mode(name: &str, mode: Mode) -> Result<Monitor, String> {
        apply_mode(name, mode)?;
        wait(Duration::from_secs(10), || {
            find_monitor()
                .filter(|m| m.width == mode.width as i32 && m.height == mode.height as i32)
        })
        .ok_or_else(|| "仮想モニターの解像度が変わりません".to_string())
    }

    /// The GDI name (`\\.\DISPLAY5`) of a display path's source.
    fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
        let mut request = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        request.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        request.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        request.header.adapterId = path.sourceInfo.adapterId;
        request.header.id = path.sourceInfo.id;
        // SAFETY: the header starts the request, and says how large the request is
        let result = unsafe { DisplayConfigGetDeviceInfo(&mut request.header) };
        (result == 0).then(|| text(&request.viewGdiDeviceName))
    }

    /// Takes the monitor `name` off the desktop, the other monitors as they are. Not saved: the next time the
    /// driver's monitor comes, Windows puts it on the desktop as before.
    fn detach(name: &str) -> Result<(), String> {
        const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
        for _ in 0..3 {
            let (mut path_count, mut mode_count) = (0u32, 0u32);
            // SAFETY: the counts are valid for the call
            let sized = unsafe {
                GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            };
            if sized != 0 {
                return Err(format!("画面の構成を取得できません（{sized}）"));
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
            // SAFETY: the lists are as long as the counts say
            let queried = unsafe {
                QueryDisplayConfig(
                    QDC_ONLY_ACTIVE_PATHS,
                    &mut path_count,
                    paths.as_mut_ptr(),
                    &mut mode_count,
                    modes.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            };
            // The displays changed between the two calls
            if queried == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if queried != 0 {
                return Err(format!("画面の構成を取得できません（{queried}）"));
            }
            paths.truncate(path_count as usize);
            modes.truncate(mode_count as usize);
            let all = paths.len();
            let mut stay: Vec<DISPLAYCONFIG_PATH_INFO> = paths
                .into_iter()
                .filter(|p| source_name(p).as_deref() != Some(name))
                .collect();
            if stay.len() == all {
                return Ok(());
            }
            if stay.is_empty() {
                return Err("他の画面がありません".to_string());
            }
            // SAFETY: without QDC_VIRTUAL_MODE_AWARE, the unions hold the mode indices
            let uses: Vec<(u32, u32)> = stay
                .iter()
                .map(|p| unsafe {
                    (
                        p.sourceInfo.Anonymous.modeInfoIdx,
                        p.targetInfo.Anonymous.modeInfoIdx,
                    )
                })
                .collect();
            let (renumbered, kept) = renumber_modes(&uses);
            if kept.iter().any(|&i| i >= modes.len()) {
                return Err("画面の構成が合いません".to_string());
            }
            for (path, (source, target)) in stay.iter_mut().zip(renumbered) {
                path.sourceInfo.Anonymous.modeInfoIdx = source;
                path.targetInfo.Anonymous.modeInfoIdx = target;
            }
            let modes: Vec<DISPLAYCONFIG_MODE_INFO> = kept.iter().map(|&i| modes[i]).collect();
            // SAFETY: the lists are as long as the counts given
            let set = unsafe {
                SetDisplayConfig(
                    stay.len() as u32,
                    stay.as_ptr(),
                    modes.len() as u32,
                    modes.as_ptr(),
                    SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
                )
            };
            return if set == 0 {
                Ok(())
            } else {
                Err(format!("仮想モニターを外せません（{set}）"))
            };
        }
        Err("画面の構成が変わり続けています".to_string())
    }

    /// Takes the monitor away (disables the driver's device). It is safe to call it when there is none. Blocks.
    ///
    /// The monitor leaves the desktop first. Disabling the device of a monitor that is on the desktop stops
    /// Windows' compositor (DWM) for good: the whole screen freezes until the graphics are reset
    /// (`Win` + `Ctrl` + `Shift` + `B`). When it cannot leave, the device stays enabled (the monitor stays).
    pub fn close() {
        use super::super::desktop::step;
        if let Some(monitor) = find_monitor() {
            step("taking the monitor off the desktop");
            if let Err(why) = detach(&monitor.name) {
                super::super::log::line(&format!("the monitor stays: {why}"));
                return;
            }
            if wait(Duration::from_secs(5), || {
                find_monitor().is_none().then_some(())
            })
            .is_none()
            {
                super::super::log::line("the monitor stays: it did not leave the desktop");
                return;
            }
            // The compositor lets go of the monitor after it left
            std::thread::sleep(Duration::from_millis(500));
            super::super::log::line("the monitor left the desktop");
        }
        step("disabling the virtual adapter (Off)");
        match run_hidden("schtasks.exe", &["/Run", "/TN", TASK_OFF]) {
            Ok(true) => super::super::log::line("Off is started (the virtual adapter is disabled)"),
            Ok(false) => super::super::log::line("Off did not start (schtasks failed)"),
            Err(why) => super::super::log::line(&format!("Off did not start: {why}")),
        }
    }

    /// The driver's adapter and its monitor as the desktop has them now, for the watch (`desktop.rs`).
    pub fn desktop_state() -> super::super::desktop::Seen {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};
        let (mut adapter, mut on_desktop) = (false, false);
        for device in display_devices() {
            if text(&device.DeviceString).contains(ADAPTER) {
                adapter = true;
                on_desktop |= device.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0;
            }
        }
        // SAFETY: no arguments to get wrong
        let monitors = unsafe { GetSystemMetrics(SM_CMONITORS) };
        super::super::desktop::Seen {
            adapter,
            on_desktop,
            monitors,
        }
    }

    /// Reads a pixel of the screen: it does not return while Windows' compositor does not answer.
    pub fn read_pixel() {
        use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
        // SAFETY: the screen's DC is released after the read; a null one is not used
        unsafe {
            let dc = GetDC(std::ptr::null_mut());
            if !dc.is_null() {
                GetPixel(dc, 0, 0);
                ReleaseDC(std::ptr::null_mut(), dc);
            }
        }
    }

    fn display_devices() -> Vec<DISPLAY_DEVICEW> {
        let mut list = Vec::new();
        let mut index = 0u32;
        loop {
            // SAFETY: a zeroed DISPLAY_DEVICEW with its size set is what the call wants
            let mut device: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            // SAFETY: `device` is valid for the call
            if unsafe { EnumDisplayDevicesW(std::ptr::null(), index, &mut device, 0) } == 0 {
                break;
            }
            index += 1;
            list.push(device);
        }
        list
    }

    /// The display devices and the monitors, for the report: one line each.
    pub fn describe_displays() -> String {
        let mut out = String::new();
        for device in display_devices() {
            let name = text(&device.DeviceName);
            let flags = device.StateFlags;
            let mut words = Vec::new();
            if flags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0 {
                words.push("on the desktop");
            }
            if flags & 0x4 != 0 {
                words.push("primary");
            }
            let rect = monitor_rect(&name)
                .map(|r| {
                    format!(
                        " at {},{} {}x{}",
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top
                    )
                })
                .unwrap_or_default();
            out.push_str(&format!(
                "{name}: {} [{}]{rect}\n",
                text(&device.DeviceString),
                words.join(", ")
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "<vdd_settings>\n    <resolutions>\n        <resolution>\n            <width>1920</width>\n            <height>1080</height>\n            <refresh_rate>60</refresh_rate>\n        </resolution>\n    </resolutions>\n</vdd_settings>\n";

    #[test]
    fn a_device_screen_keeps_its_shape_and_is_as_large_as_it_is_worth() {
        let mode = |w, h| Mode {
            width: w,
            height: h,
            hz: 60,
        };
        assert_eq!(fit_mode((1600, 2560), 100), mode(1600, 2560));
        assert_eq!(fit_mode((2560, 1600), 100), mode(2560, 1600));
        assert_eq!(fit_mode((1080, 2400), 100), mode(1080, 2400));
        assert_eq!(fit_mode((2400, 1080), 100), mode(2400, 1080));
        assert_eq!(fit_mode((1440, 3120), 100), mode(1180, 2560));
        assert_eq!(fit_mode((1904, 3040), 100), mode(1602, 2560));
        assert_eq!(fit_mode((1201, 1999), 100), mode(1200, 1998));
    }

    #[test]
    fn the_way_up_the_device_is_held_picks_one_of_two_shapes() {
        let mode = |w, h| Mode {
            width: w,
            height: h,
            hz: 60,
        };
        let tall = fit_mode((1904, 3040), 75);
        let wide = fit_mode((3040, 1904), 75);
        assert_eq!(tall, mode(1202, 1920));
        assert_eq!(tall.turned(), wide);
        assert_eq!(wide.turned(), tall);
        // From either shape, the one that is asked for
        for base in [tall, wide] {
            assert_eq!(shaped(base, false), tall);
            assert_eq!(shaped(base, true), wide);
        }
        // A monitor that is square has no other shape
        let square = mode(1000, 1000);
        assert_eq!(shaped(square, true), square);
        assert_eq!(shaped(square, false), square);
    }

    #[test]
    fn a_percent_makes_the_picture_smaller() {
        let mode = |w, h| Mode {
            width: w,
            height: h,
            hz: 60,
        };
        assert_eq!(fit_mode((1080, 2424), 75), mode(810, 1818));
        assert_eq!(fit_mode((1080, 2424), 50), mode(540, 1212));
        assert_eq!(fit_mode((2424, 1080), 50), mode(1212, 540));
        // The cap comes first
        assert_eq!(fit_mode((1904, 3040), 50), mode(800, 1280));
    }

    #[test]
    fn finds_a_mode_in_the_settings() {
        let mode = |w, h, hz| Mode {
            width: w,
            height: h,
            hz,
        };
        assert!(xml_has_mode(XML, mode(1920, 1080, 60)));
        assert!(!xml_has_mode(XML, mode(1920, 1080, 90)));
        assert!(!xml_has_mode(XML, mode(2560, 1600, 60)));
        assert!(!xml_has_mode("<vdd_settings/>", mode(1920, 1080, 60)));
    }

    #[test]
    fn adds_a_mode_once() {
        let mode = Mode {
            width: 2560,
            height: 1600,
            hz: 60,
        };
        let next = xml_with_mode(XML, mode).unwrap();
        assert!(xml_has_mode(&next, mode));
        assert!(xml_has_mode(
            &next,
            Mode {
                width: 1920,
                height: 1080,
                hz: 60
            }
        ));
        assert_eq!(xml_with_mode(&next, mode).unwrap(), next);
        assert!(next.ends_with("</resolutions>\n</vdd_settings>\n"));
        assert_eq!(xml_with_mode("<vdd_settings/>", mode), None);
    }

    #[test]
    fn the_modes_of_the_paths_that_stay_are_renumbered() {
        const NONE: u32 = u32::MAX;
        // Two paths stay, and the one between them (modes 2 and 3) left
        let (renumbered, kept) = renumber_modes(&[(1, 0), (5, 4)]);
        assert_eq!(renumbered, vec![(0, 1), (2, 3)]);
        assert_eq!(kept, vec![1, 0, 5, 4]);
        // No mode, and a mode that two paths share (a clone)
        let (renumbered, kept) = renumber_modes(&[(3, NONE), (3, 6)]);
        assert_eq!(renumbered, vec![(0, NONE), (0, 1)]);
        assert_eq!(kept, vec![3, 6]);
        assert_eq!(renumber_modes(&[]), (vec![], vec![]));
    }

    #[test]
    fn a_pipe_message_is_utf16() {
        assert_eq!(pipe_message("AB"), vec![b'A', 0, b'B', 0]);
    }

    #[test]
    fn base64_of_text() {
        assert_eq!(base64_of(b""), "");
        assert_eq!(base64_of(b"f"), "Zg==");
        assert_eq!(base64_of(b"fo"), "Zm8=");
        assert_eq!(base64_of(b"foo"), "Zm9v");
        assert_eq!(base64_of(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn the_install_script_has_what_it_needs_and_nothing_left_to_fill() {
        let script = install_script(std::path::Path::new(r"C:\ProgramData\Pinohub\display"));
        for placeholder in [
            "@PROTECT@",
            "@DIR@",
            "@SETTINGS@",
            "@DRIVER_URL@",
            "@DRIVER_SHA256@",
            "@NEFCON_URL@",
            "@NEFCON_SHA256@",
            "@TASK_ON@",
            "@TASK_OFF@",
            "@DEVICE_SCRIPT@",
        ] {
            assert!(!script.contains(placeholder), "{placeholder}");
        }
        assert!(script.contains(DRIVER_SHA256));
        assert!(script.contains(NEFCON_SHA256));
        assert!(script.contains("Register-ScheduledTask -TaskName 'Pinohub Display On'"));
        assert!(script.contains("Register-ScheduledTask -TaskName 'Pinohub Display Off'"));
        assert!(script.contains(r"$dir = 'C:\ProgramData\Pinohub\display'"));
        // Nothing is downloaded into, or run from, a folder the user can change
        assert!(!script.contains("$env:TEMP 'pinohub-vdd'"));
        assert!(
            script.find("Set-ProtectedFolder $parent").unwrap()
                < script.find("Set-ProtectedFolder $work").unwrap()
        );
        assert!(
            script.find("Set-ProtectedFolder $work").unwrap()
                < script.find("Get-Checked '").unwrap()
        );
    }
}
