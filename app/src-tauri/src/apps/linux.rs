//! Linux: an app is a deb, installed with `pkexec dpkg -i` (which asks for the password).
//! The deb's package and executable are named `Entry::product` (the id for most apps).

use super::{
    after_install::Notice,
    catalog::{AfterInstall, Entry, Package},
    parse, Failure, Installed,
};
use std::{
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};
use tauri::{AppHandle, Manager};

/// What this OS downloads for an app.
pub const PACKAGE: Package = Package::Deb;

fn deb_version(entry: &Entry) -> Option<String> {
    let out = Command::new("dpkg-query")
        .args(["-W", "-f=${db:Status-Abbrev}\t${Version}\n", entry.product])
        .output()
        .ok()?;
    parse::dpkg_version(&String::from_utf8_lossy(&out.stdout))
}

pub fn installed(entry: &Entry) -> Option<Installed> {
    deb_version(entry).map(|version| Installed { version })
}

/// Stops the core and restarts Pinohub after a self-update.
pub fn restart_self(app: &AppHandle) -> ! {
    if let Some(tunnel) = app.try_state::<crate::tunnel::Tunnel>() {
        tunnel.stop_now();
    }
    app.restart()
}

/// Pinohub itself: the deb goes in, then the app starts again (the core is ended first, as when the app exits).
pub fn install_self(entry: &Entry, file: &Path, app: &AppHandle) -> Result<(), Failure> {
    install(entry, file)?;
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

pub fn install(_entry: &Entry, file: &Path) -> Result<(), Failure> {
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

/// The installed program of the deb, for the step after an install (`after_install`): not what PATH finds first (a build
/// in ~/.local would be another one). In a process group of its own, so that Ctrl+C on Pinohub's terminal does not stop
/// it half way.
pub fn after_install_command(entry: &Entry) -> Option<Command> {
    let mut command = Command::new(Path::new("/usr/bin").join(entry.product));
    command.process_group(0);
    Some(command)
}

/// What is left to the user when the step after an install did not do it.
pub fn restart_notice(action: AfterInstall, _was_installed: bool) -> Option<Notice> {
    match action {
        // A first install too: fcitx5 finds a new addon only when it starts
        AfterInstall::ReloadIme => Some(Notice::RestartFcitx5),
    }
}

/// Starts the app (not waiting for it).
pub fn launch(entry: &Entry) -> Result<(), String> {
    if installed(entry).is_none() {
        return Err("not installed".into());
    }
    let mut child = Command::new(entry.product)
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

    #[test]
    fn the_step_after_an_install_runs_the_program_of_the_deb() {
        let kakiume = super::super::catalog::by_id("kakiume").unwrap();
        let command = after_install_command(kakiume).unwrap();
        assert_eq!(command.get_program(), "/usr/bin/kakiume-tool");
        // On a first install too: fcitx5 finds a new addon only when it starts
        let reload = AfterInstall::ReloadIme;
        assert_eq!(restart_notice(reload, false), Some(Notice::RestartFcitx5));
    }
}
