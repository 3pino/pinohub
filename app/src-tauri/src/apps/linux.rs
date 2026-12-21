//! Linux: an app is a deb (installed with `pkexec dpkg -i`, which asks for the password) or an AppImage
//! that pinohub placed in `~/.local/share/pinohub/apps` (named `<app>_<version>_amd64.AppImage`, so the
//! version is in the name). A deb that is installed wins; with neither, a system with dpkg gets the deb. An app
//! without an AppImage (`Entry::appimage`) is always the deb.
//! The deb's package and executable are named `Entry::product` (the id for most apps).

use super::{
    catalog::{self, Entry, Package},
    parse, Failure, Installed,
};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tauri::{AppHandle, Manager};

fn apps_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("pinohub").join("apps"))
}

fn has_dpkg() -> bool {
    Command::new("dpkg-query")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn deb_version(entry: &Entry) -> Option<String> {
    let out = Command::new("dpkg-query")
        .args(["-W", "-f=${db:Status-Abbrev}\t${Version}\n", entry.product])
        .output()
        .ok()?;
    parse::dpkg_version(&String::from_utf8_lossy(&out.stdout))
}

/// The newest AppImage of the app in the apps folder: its version and path.
fn appimage(entry: &Entry) -> Option<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(apps_dir()?)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            Some((parse::appimage_version(entry.id, &name)?, e.path()))
        })
        .collect();
    found.sort_by(|a, b| catalog::compare_versions(&a.0, &b.0));
    found.pop()
}

pub fn installed(entry: &Entry) -> Option<Installed> {
    if let Some(version) = deb_version(entry) {
        return Some(Installed {
            version,
            package: Package::Deb,
        });
    }
    if !entry.appimage {
        return None;
    }
    appimage(entry).map(|(version, _)| Installed {
        version,
        package: Package::AppImage,
    })
}

/// What to download for the app: the kind it is installed as, or the system's default.
pub fn package_for(entry: &Entry) -> Package {
    installed(entry)
        .map(|i| i.package)
        .unwrap_or(if !entry.appimage || has_dpkg() {
            Package::Deb
        } else {
            Package::AppImage
        })
}

pub fn install(entry: &Entry, package: Package, file: &Path) -> Result<(), Failure> {
    match package {
        Package::Deb => install_deb(file),
        _ => install_appimage(entry, file),
    }
}

/// Stops the core and restarts Pinohub after a self-update.
pub fn restart_self(app: &AppHandle) -> ! {
    if let Some(tunnel) = app.try_state::<crate::tunnel::Tunnel>() {
        tunnel.stop_now();
    }
    app.restart()
}

/// Pinohub itself: the deb goes in, then the app starts again (the core is ended first, as when the app exits).
pub fn install_self(
    entry: &Entry,
    package: Package,
    file: &Path,
    app: &AppHandle,
) -> Result<(), Failure> {
    install(entry, package, file)?;
    restart_self(app)
}

/// Installs one or more `.deb` files with a single `pkexec dpkg -i` call (at most one auth prompt,
/// no shell string). On partial failure, checks each package's installed version with `dpkg-query`.
pub fn install_debs(items: &[(&Entry, &str, &Path)]) -> Vec<Result<(), Failure>> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut cmd = Command::new("pkexec");
    cmd.args(["dpkg", "-i"]);
    for (_, _, file) in items {
        cmd.arg(file);
    }
    let out = match cmd.stdin(Stdio::null()).output() {
        Ok(out) => out,
        Err(e) => {
            let msg = format!("pkexec を起動できません（{e}）");
            return items
                .iter()
                .map(|_| Err(Failure::install(msg.clone())))
                .collect();
        }
    };
    if out.status.success() {
        return items.iter().map(|_| Ok(())).collect();
    }
    // pkexec: 126 = the password dialog was dismissed, 127 = not authorized
    match out.status.code() {
        Some(126) => items
            .iter()
            .map(|_| {
                Err(Failure::install(
                    "管理者権限の認証が取り消されました".into(),
                ))
            })
            .collect(),
        Some(127) => items
            .iter()
            .map(|_| Err(Failure::install("管理者権限の認証に失敗しました".into())))
            .collect(),
        _ => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            items
                .iter()
                .map(|(entry, version, _)| {
                    if deb_version(entry)
                        .is_some_and(|v| parse::deb_version_matches(&v, version))
                    {
                        Ok(())
                    } else {
                        Err(Failure::install(parse::deb_error_for(
                            &stderr,
                            entry.product,
                        )))
                    }
                })
                .collect()
        }
    }
}

fn install_deb(file: &Path) -> Result<(), Failure> {
    let out = Command::new("pkexec")
        .args(["dpkg", "-i"])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Failure::install(format!("pkexec を起動できません（{e}）")))?;
    if out.status.success() {
        return Ok(());
    }
    // pkexec: 126 = the password dialog was dismissed, 127 = not authorized
    match out.status.code() {
        Some(126) => Err(Failure::install(
            "管理者権限の認証が取り消されました".into(),
        )),
        Some(127) => Err(Failure::install("管理者権限の認証に失敗しました".into())),
        _ => {
            let text = String::from_utf8_lossy(&out.stderr);
            Err(Failure::install(parse::deb_error_for(&text, "")))
        }
    }
}

fn install_appimage(entry: &Entry, file: &Path) -> Result<(), Failure> {
    let dir = apps_dir().ok_or_else(|| Failure::install("保存先のフォルダがありません".into()))?;
    let name = file
        .file_name()
        .ok_or_else(|| Failure::install("ファイル名がありません".into()))?;
    let io = |e: std::io::Error| Failure::install(e.to_string());
    std::fs::create_dir_all(&dir).map_err(io)?;
    let tmp = dir.join(format!("{}.part", name.to_string_lossy()));
    std::fs::copy(file, &tmp).map_err(io)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(io)?;
    let dest = dir.join(name);
    std::fs::rename(&tmp, &dest).map_err(io)?;
    // The older ones of the app go
    for e in std::fs::read_dir(&dir).map_err(io)?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if parse::appimage_version(entry.id, &n).is_some() && e.path() != dest {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(())
}

/// Starts the app (not waiting for it).
pub fn launch(entry: &Entry) -> Result<(), String> {
    let mut cmd = match installed(entry) {
        Some(Installed {
            package: Package::Deb,
            ..
        }) => Command::new(entry.product),
        Some(_) => Command::new(appimage(entry).ok_or("not installed")?.1),
        None => return Err("not installed".into()),
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Collect it when it ends, so it does not stay a zombie
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An AppImage lands in the apps folder, executable, and the older ones of the same app go.
    #[test]
    fn an_appimage_replaces_the_older_ones() {
        let root = std::env::temp_dir().join(format!("pinohub-linux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::env::set_var("XDG_DATA_HOME", root.join("data"));
        let entry = catalog::by_id("fixplor").unwrap();
        let dir = apps_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fixplor_0.1.44_amd64.AppImage"), b"old").unwrap();
        std::fs::write(dir.join("disnans_0.2.1_amd64.AppImage"), b"other app").unwrap();
        let file = root.join("fixplor_0.1.45_amd64.AppImage");
        std::fs::write(&file, b"new").unwrap();

        install_appimage(entry, &file)
            .map_err(|f| f.message)
            .unwrap();

        let dest = dir.join("fixplor_0.1.45_amd64.AppImage");
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert_eq!(
            std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert!(!dir.join("fixplor_0.1.44_amd64.AppImage").exists());
        assert!(dir.join("disnans_0.2.1_amd64.AppImage").exists());
        assert_eq!(appimage(entry).map(|a| a.0).as_deref(), Some("0.1.45"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
