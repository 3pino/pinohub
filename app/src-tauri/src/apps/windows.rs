//! Windows: the NSIS installer of an app (`/P`: passive, it shows its progress and asks nothing). What is
//! installed is in the registry, under `Software\Microsoft\Windows\CurrentVersion\Uninstall\<product name>`
//! (HKCU for a per-user install, HKLM for a machine-wide one): `DisplayVersion`, `InstallLocation`, `MainBinaryName`.

use super::{
    catalog::{Entry, Package},
    parse, Failure, Installed,
};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The text `reg query` prints for the app's key, from HKCU or else HKLM.
fn registry(entry: &Entry) -> Option<String> {
    ["HKCU", "HKLM"].iter().find_map(|root| {
        let key = format!(
            r"{root}\Software\Microsoft\Windows\CurrentVersion\Uninstall\{}",
            entry.id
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
    Some(Installed {
        version,
        package: Package::Setup,
    })
}

pub fn package_for(_entry: &Entry) -> Package {
    Package::Setup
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

pub fn install(entry: &Entry, _package: Package, file: &Path) -> Result<(), Failure> {
    let status = Command::new(file)
        .args(installer_args(installed(entry).is_some()))
        .stdin(Stdio::null())
        .status()
        .map_err(|e| Failure::install(format!("インストーラーを起動できません（{e}）")))?;
    if status.success() {
        Ok(())
    } else {
        Err(Failure::install(format!(
            "インストーラーが終了コード {} で終わりました",
            status.code().unwrap_or(-1)
        )))
    }
}

fn exe_path(entry: &Entry) -> Option<PathBuf> {
    let out = registry(entry)?;
    let dir = parse::unquote(&parse::reg_value(&out, "InstallLocation")?).to_string();
    let exe =
        parse::reg_value(&out, "MainBinaryName").unwrap_or_else(|| format!("{}.exe", entry.id));
    Some(PathBuf::from(dir).join(exe))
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
    fn an_update_does_not_make_the_shortcuts_again() {
        assert_eq!(installer_args(false), ["/P"]);
        assert_eq!(installer_args(true), ["/P", "/UPDATE"]);
    }
}
