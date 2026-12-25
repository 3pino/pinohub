//! Windows: the NSIS installer of an app (`/P`: passive, it shows its progress and asks nothing). What is
//! installed is in the registry, under `Software\Microsoft\Windows\CurrentVersion\Uninstall\<product name>`
//! (HKCU for a per-user install, HKLM for a machine-wide one): `DisplayVersion`, `InstallLocation`, `MainBinaryName`.
//! The product name is `Entry::product` (the id for most apps). An installer for every user of the PC
//! (`Entry::machine_wide`) is started with the administrator's rights.

use super::{
    after_install::Notice,
    catalog::{AfterInstall, Entry, Package},
    parse, Failure, Installed,
};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tauri::{AppHandle, Manager};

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
        let out = Command::new("reg")
            .args(["query", &key])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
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

/// Runs the installer to its end; its exit code.
fn run_setup(entry: &Entry, file: &Path, args: &[&str]) -> std::io::Result<i32> {
    let status = if entry.machine_wide {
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
            .stdin(Stdio::null())
            .status()?
    } else {
        Command::new(file)
            .args(args)
            .stdin(Stdio::null())
            .status()?
    };
    Ok(status.code().unwrap_or(-1))
}

pub fn install(entry: &Entry, file: &Path) -> Result<(), Failure> {
    let code = run_setup(entry, file, installer_args(installed(entry).is_some()))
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

/// Pinohub itself: the installer runs on its own (`/R`: it starts the new version when it is done) while this app
/// ends, core included (its file is replaced). The installer ends what is still running, as the Tauri updater's does.
pub fn install_self(_entry: &Entry, file: &Path, app: &AppHandle) -> Result<(), Failure> {
    Command::new(file)
        .args(["/P", "/UPDATE", "/R"])
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Failure::install(format!("インストーラーを起動できません（{e}）")))?;
    // On a failed spawn, leave the running connection alone.
    if let Some(tunnel) = app.try_state::<crate::tunnel::Tunnel>() {
        tunnel.stop_now();
    }
    app.exit(0);
    Ok(())
}

fn exe_path(entry: &Entry) -> Option<PathBuf> {
    let out = registry(entry)?;
    let dir = parse::unquote(&parse::reg_value(&out, "InstallLocation")?).to_string();
    let exe = parse::reg_value(&out, "MainBinaryName")
        .unwrap_or_else(|| format!("{}.exe", entry.product));
    Some(PathBuf::from(dir).join(exe))
}

/// The installed program, for the step after an install (`after_install`).
pub fn after_install_command(entry: &Entry) -> Option<Command> {
    let mut command = Command::new(exe_path(entry)?);
    command.creation_flags(CREATE_NO_WINDOW);
    Some(command)
}

/// What is left to the user when the step after an install did not do it.
pub fn restart_notice(action: AfterInstall, was_installed: bool) -> Option<Notice> {
    match action {
        // The applications that loaded the old DLL; a first install has none
        AfterInstall::ReloadIme => was_installed.then_some(Notice::RestartInputApps),
    }
}

/// Starts the app (not waiting for it).
pub fn launch(entry: &Entry) -> Result<(), String> {
    let exe = exe_path(entry).ok_or("not installed")?;
    let mut child = Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_install_of_the_input_method_needs_no_restart_of_applications() {
        let reload = AfterInstall::ReloadIme;
        assert_eq!(restart_notice(reload, true), Some(Notice::RestartInputApps));
        assert_eq!(restart_notice(reload, false), None);
    }

    #[test]
    fn an_update_does_not_make_the_shortcuts_again() {
        assert_eq!(installer_args(false), ["/P"]);
        assert_eq!(installer_args(true), ["/P", "/UPDATE"]);
    }
}
