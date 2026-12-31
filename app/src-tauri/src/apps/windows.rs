//! Windows: the NSIS installer of an app (`/P`: passive, it shows its progress and asks nothing). What is
//! installed is in the registry, under `Software\Microsoft\Windows\CurrentVersion\Uninstall\<product name>`
//! (HKCU for a per-user install, HKLM for a machine-wide one): `DisplayVersion`, `InstallLocation`, `MainBinaryName`.
//! The product name is `Entry::product` (the id for most apps). An installer for every user of the PC
//! (`Entry::machine_wide`) is started with the administrator's rights.

use super::{
    catalog::{Entry, Package},
    parse,
    running::{same_program, Proc},
    Failure, Installed,
};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tauri::AppHandle;
use tauri_kit::session_end::{self, CREATE_DEFAULT_ERROR_MODE};
use tokio::sync::watch;
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_SUCCESS, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, RECT, WAIT_OBJECT_0,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        Registry::{
            RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
            KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
        },
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            CreateEventW, GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
            WaitForMultipleObjects, INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        },
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
        IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_TOOLWINDOW,
    },
};

/// What this OS downloads for an app.
pub const PACKAGE: Package = Package::Setup;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// The text `reg query` prints for the app's key, from HKCU or else HKLM.
fn registry(entry: &Entry) -> Option<String> {
    ["HKCU", "HKLM"].iter().find_map(|root| {
        let key = format!(
            r"{root}\Software\Microsoft\Windows\CurrentVersion\Uninstall\{}",
            entry.product
        );
        let out = session_end::output(
            Command::new("reg")
                .args(["query", &key])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null()),
        )
        .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

pub fn installed(entry: &Entry) -> Option<Installed> {
    let version = parse::reg_value(&registry(entry)?, "DisplayVersion")?;
    Some(Installed { version })
}

/// Signals `changes` whenever a program is installed, updated or removed (the registry's uninstall keys, this user's
/// and the PC's), from a thread that waits for as long as pinohub runs.
pub fn watch_installs(changes: watch::Sender<()>) -> Option<std::thread::JoinHandle<()>> {
    let wait = move || {
        let path: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Uninstall"
            .encode_utf16()
            .chain([0])
            .collect();
        let arm = |(key, event): (HKEY, HANDLE)| {
            let filter = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
            // SAFETY: an open key and an event, neither of which is closed. The watch belongs to this thread, which
            // does not end while it waits
            unsafe { RegNotifyChangeKeyValue(key, 1, filter, event, 1) == ERROR_SUCCESS }
        };
        let watched: Vec<(HKEY, HANDLE)> = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .filter_map(|root| {
                let mut key: HKEY = std::ptr::null_mut();
                // SAFETY: `path` ends with 0, and `key` is written on success
                let opened = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_NOTIFY, &mut key) };
                // SAFETY: an unnamed event which resets itself, not signalled
                let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
                (opened == ERROR_SUCCESS && !event.is_null() && arm((key, event)))
                    .then_some((key, event))
            })
            .collect();
        let events: Vec<HANDLE> = watched.iter().map(|(_, event)| *event).collect();
        loop {
            // SAFETY: `events` holds as many open handles as it is said to
            let woken = unsafe {
                WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, INFINITE)
            };
            // None: the wait failed. Armed again before the reading which the signal asks for, so that a change during
            // it wakes this again
            let Some(&one) = watched.get(woken.wrapping_sub(WAIT_OBJECT_0) as usize) else {
                return;
            };
            if !arm(one) {
                return;
            }
            changes.send_replace(());
        }
    };
    std::thread::Builder::new()
        .name("pinohub-installs".into())
        .spawn(wait)
        .ok()
}

/// The installer's arguments. `/P`: passive. `/UPDATE`: the app is already installed, so the installer does not
/// make the desktop and Start menu shortcuts again (a passive install makes them; the Tauri updater passes `/UPDATE`
/// for the same reason), and does not ask about reinstalling.
fn installer_args(already_installed: bool) -> &'static [&'static str] {
    if already_installed {
        &["/P", "/UPDATE"]
    } else {
        &["/P"]
    }
}

/// How an installer for every user of the PC is started. It asks for the administrator's rights (UAC), which a plain
/// spawn cannot answer (it fails with error 740), so PowerShell's `Start-Process -Verb RunAs` starts it and waits. The
/// file and the arguments come through the environment, so nothing needs quoting. A dismissed prompt ends with 1223.
const ELEVATED: &str = "try { $p = Start-Process -FilePath $env:PINOHUB_SETUP -ArgumentList $env:PINOHUB_SETUP_ARGS -Verb RunAs -Wait -PassThru } catch { exit 1223 }; exit $p.ExitCode";

/// Windows' ERROR_CANCELLED.
const CANCELLED: i32 = 1223;

/// Runs the installer to its end, with the administrator's rights when `elevate`; its exit code.
fn run_setup(elevate: bool, file: &Path, args: &[&str]) -> std::io::Result<i32> {
    let status = if elevate {
        session_end::status(
            Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    ELEVATED,
                ])
                .env("PINOHUB_SETUP", file)
                .env("PINOHUB_SETUP_ARGS", args.join(" "))
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null()),
        )?
    } else {
        session_end::status(
            Command::new(file)
                .args(args)
                // The installer shows Windows' own dialogs as when the user starts it
                .creation_flags(CREATE_DEFAULT_ERROR_MODE)
                .stdin(Stdio::null()),
        )?
    };
    Ok(status.code().unwrap_or(-1))
}

/// Whether the app still runs as administrator while the user is one: its installer, to end it, needs the same
/// rights. (A version with the update mechanism has quit before this; only an older one is still there.)
fn runs_as_administrator(entry: &Entry) -> bool {
    let Some(exe) = exe(entry) else {
        return false;
    };
    crate::tunnel::administrator() && processes(&exe).iter().any(|p| !may_end(p.pid))
}

pub fn install(entry: &Entry, file: &Path) -> Result<(), Failure> {
    let elevate = entry.machine_wide || runs_as_administrator(entry);
    let code = run_setup(elevate, file, installer_args(installed(entry).is_some()))
        .map_err(|e| Failure::install(format!("インストーラーを起動できません（{e}）")))?;
    match code {
        0 => Ok(()),
        CANCELLED => Err(Failure::install(
            "管理者権限の認証が取り消されました".into(),
        )),
        code => Err(Failure::install(format!(
            "インストーラーが終了コード {code} で終わりました"
        ))),
    }
}

/// Waits for Pinohub's installer, and starts Pinohub again when the installer ended without doing so (it failed).
const WATCH: &str = "Wait-Process -Id $env:PINOHUB_SETUP_PID -ErrorAction SilentlyContinue; Start-Sleep -Seconds 5; $session = (Get-Process -Id $PID).SessionId; if (-not (Get-Process -Name $env:PINOHUB_NAME -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session })) { Start-Process -FilePath $env:PINOHUB_EXE }";

fn watch_setup(setup: u32) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let name = exe.file_stem().unwrap_or_default().to_owned();
    session_end::spawn(
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", WATCH])
            .env("PINOHUB_SETUP_PID", setup.to_string())
            .env("PINOHUB_NAME", name)
            .env("PINOHUB_EXE", &exe)
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map(drop)
}

/// Pinohub itself, once it has saved (`running::update_self`): the installer runs on its own (`/R`: it starts the new
/// version when it is done) while this app ends (its files are replaced).
pub fn install_self(file: &Path, app: &AppHandle) -> Result<(), Failure> {
    let setup = session_end::spawn(
        Command::new(file)
            .args(["/P", "/UPDATE", "/R"])
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_DEFAULT_ERROR_MODE)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map_err(|e| Failure::install(format!("インストーラーを起動できません（{e}）")))?;
    if let Err(e) = watch_setup(setup.id()) {
        crate::diag::warn("apps", &format!("cannot watch the installer: {e}"));
    }
    app.exit(0);
    Ok(())
}

/// The installed program of the app.
pub fn exe(entry: &Entry) -> Option<PathBuf> {
    let out = registry(entry)?;
    let dir = parse::unquote(&parse::reg_value(&out, "InstallLocation")?).to_string();
    let exe = parse::reg_value(&out, "MainBinaryName")
        .unwrap_or_else(|| format!("{}.exe", entry.product));
    Some(PathBuf::from(dir).join(exe))
}

/// Nothing runs after an install on Windows: the applications being typed into keep the old version until they
/// start again, which is not the user's to do.
pub fn after_install_command(_entry: &Entry) -> Option<Command> {
    None
}

/// The Windows session of a process: another user's processes are in other sessions.
fn session(pid: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: writes the one number it is given
    (unsafe { ProcessIdToSessionId(pid, &mut session) } != 0).then_some(session)
}

/// The program a process runs.
fn program_of(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed; the buffer is as large as it is said to be
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length);
        CloseHandle(process);
        (ok != 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// Whether this process may end that one (not one that runs as administrator while this one does not).
fn may_end(pid: u32) -> bool {
    // SAFETY: the handle, if any, is closed at once
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if process.is_null() {
            return false;
        }
        CloseHandle(process);
        true
    }
}

/// The processes of the program in this user's session.
pub fn processes(exe: &Path) -> Vec<Proc> {
    let mut found = Vec::new();
    let Some(name) = exe.file_name().and_then(|n| n.to_str()) else {
        return found;
    };
    // SAFETY: takes nothing and cannot fail
    let Some(mine) = session(unsafe { GetCurrentProcessId() }) else {
        return found;
    };
    // SAFETY: the snapshot is closed; the entry says its own size
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let pid = entry.th32ProcessID;
            if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case(name)
                && session(pid) == Some(mine)
                && program_of(pid).is_some_and(|p| same_program(Path::new(&p), exe))
            {
                found.push(Proc { pid, file: (0, 0) });
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    found
}

/// Whether one of the processes shows a window (a minimized one counts; one closed to the tray does not).
pub fn has_window(processes: &[Proc]) -> bool {
    struct Search<'a> {
        processes: &'a [Proc],
        found: bool,
    }

    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `search` is the Search that EnumWindows was given, and lives until it returns
        let search = unsafe { &mut *(search as *mut Search) };
        let mut pid = 0;
        // SAFETY: `window` is the one being listed; the out pointers are to locals
        let shown = unsafe {
            GetWindowThreadProcessId(window, &mut pid);
            let mut at: RECT = std::mem::zeroed();
            IsWindowVisible(window) != 0
                && GetWindow(window, GW_OWNER).is_null()
                && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
                && GetWindowRect(window, &mut at) != 0
                && at.right > at.left
                && at.bottom > at.top
        };
        if shown && search.processes.iter().any(|p| p.pid == pid) {
            search.found = true;
            return 0;
        }
        1
    }

    let mut search = Search {
        processes,
        found: false,
    };
    // SAFETY: the callback reads and writes `search` only while this call runs
    unsafe { EnumWindows(Some(look), &mut search as *mut Search as LPARAM) };
    search.found
}

/// Starts the app (not waiting for it). `hidden`: in the tray, without the window.
pub fn launch(entry: &Entry, hidden: bool) -> Result<(), String> {
    let exe = exe(entry).ok_or("not installed")?;
    let mut command = Command::new(exe);
    if hidden {
        command.arg(crate::tray::HIDDEN_ARG);
    }
    let command = super::at_home(&mut command)
        // It outlives Pinohub and its console, and shows Windows' own dialogs as when the user starts it
        .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_DEFAULT_ERROR_MODE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = session_end::spawn(command).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_runs_after_an_install() {
        let kakiume = super::super::catalog::by_id("kakiume").unwrap();
        assert!(after_install_command(kakiume).is_none());
    }

    #[test]
    fn an_update_does_not_make_the_shortcuts_again() {
        assert_eq!(installer_args(false), ["/P"]);
        assert_eq!(installer_args(true), ["/P", "/UPDATE"]);
    }
}
