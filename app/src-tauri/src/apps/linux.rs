//! Linux: an app is a deb, installed with `pkexec dpkg -i` (which asks for the password).
//! The deb's package is named `Entry::product` (the id for most apps), and its desktop file names the program.
//! A running app keeps the old program until it starts again (`running`).

use super::{
    catalog::{Entry, Package},
    parse,
    running::Proc,
    Failure, Installed,
};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tauri_kit::session_end;
use tokio::sync::watch;

/// What this OS downloads for an app.
pub const PACKAGE: Package = Package::Deb;

fn deb_version(entry: &Entry) -> Option<String> {
    let out = session_end::output(Command::new("dpkg-query").args([
        "-W",
        "-f=${db:Status-Abbrev}\t${Version}\n",
        entry.product,
    ]))
    .ok()?;
    parse::dpkg_version(&String::from_utf8_lossy(&out.stdout))
}

pub fn installed(entry: &Entry) -> Option<Installed> {
    deb_version(entry).map(|version| Installed { version })
}

/// Signals `changes` whenever dpkg rewrites its record of the installed packages, while what is returned is kept.
pub fn watch_installs(changes: watch::Sender<()>) -> Option<RecommendedWatcher> {
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // Changes only: dpkg-query, which the reading runs, opens the file too
        if event.is_ok_and(|e| {
            matches!(e.kind, EventKind::Create(_) | EventKind::Modify(_))
                && e.paths.iter().any(|path| path.ends_with("status"))
        }) {
            changes.send_replace(());
        }
    });
    let started = watcher.and_then(|mut watcher| {
        watcher.watch(Path::new("/var/lib/dpkg"), RecursiveMode::NonRecursive)?;
        Ok(watcher)
    });
    started
        .inspect_err(|e| {
            crate::diag::warn("apps", &format!("cannot watch the installed packages: {e}"));
        })
        .ok()
}

/// The installed program of the app: what its desktop file runs.
pub fn exe(entry: &Entry) -> Option<PathBuf> {
    installed(entry)?;
    let desktop = Path::new("/usr/share/applications").join(format!("{}.desktop", entry.product));
    let text = std::fs::read_to_string(desktop).unwrap_or_default();
    let program = parse::desktop_exec(&text).unwrap_or(entry.product);
    // An absolute `Exec` replaces the folder
    Some(Path::new("/usr/bin").join(program))
}

/// Whether a process whose `/proc/<pid>/exe` is `link` runs `exe`, or what was there before a package was installed
/// over it.
fn runs(link: &Path, exe: &Path) -> bool {
    let (Some(link), Some(exe)) = (link.to_str(), exe.to_str()) else {
        return false;
    };
    link.strip_prefix(exe)
        .is_some_and(|rest| matches!(rest, "" | " (deleted)" | ".dpkg-tmp (deleted)"))
}

/// The device and inode of the program a process runs (also once its file was replaced); None when it has ended.
fn program_of(pid: u32) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(format!("/proc/{pid}/exe")).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// This user's processes of the program.
pub fn processes(exe: &Path) -> Vec<Proc> {
    // SAFETY: takes nothing and cannot fail
    let me = unsafe { libc::getuid() };
    let Ok(all) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    all.flatten()
        .filter_map(|folder| {
            let pid: u32 = folder.file_name().to_str()?.parse().ok()?;
            // The folder of a process belongs to its user
            if folder.metadata().ok()?.uid() != me {
                return None;
            }
            let link = std::fs::read_link(folder.path().join("exe")).ok()?;
            if !runs(&link, exe) {
                return None;
            }
            let file = program_of(pid)?;
            Some(Proc { pid, file })
        })
        .collect()
}

/// How long an app may take to end after SIGTERM.
const END_WAIT: Duration = Duration::from_secs(10);

/// Ends (SIGTERM) those of the processes that still run the same program, and waits for them. True when at least one
/// ran and all have ended: the app is then to be started again.
pub fn terminate(processes: &[Proc]) -> bool {
    let still = |p: &&Proc| program_of(p.pid) == Some(p.file);
    let running: Vec<&Proc> = processes.iter().filter(still).collect();
    if running.is_empty() {
        return false;
    }
    for p in &running {
        // SAFETY: only sends a signal, to a process of this user that was found just now
        unsafe { libc::kill(p.pid as libc::pid_t, libc::SIGTERM) };
    }
    let deadline = Instant::now() + END_WAIT;
    while running.iter().any(still) {
        if Instant::now() >= deadline {
            crate::diag::warn("apps", "an app did not end after SIGTERM");
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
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
    let out = match session_end::output(cmd.stdin(Stdio::null())) {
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
                    if deb_version(entry).is_some_and(|v| parse::deb_version_matches(&v, version)) {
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

/// The installed program of the deb, for the step after an install (`after_install`): not what PATH finds first (a build
/// in ~/.local would be another one). In a process group of its own, so that Ctrl+C on Pinohub's terminal does not stop
/// it half way.
pub fn after_install_command(entry: &Entry) -> Option<Command> {
    let mut command = Command::new(Path::new("/usr/bin").join(entry.product));
    command.process_group(0);
    Some(command)
}

/// Starts the app (not waiting for it). `hidden`: in the tray, without the window.
pub fn launch(entry: &Entry, hidden: bool) -> Result<(), String> {
    let mut command = Command::new(exe(entry).ok_or("not installed")?);
    if hidden {
        command.arg(crate::tray::HIDDEN_ARG);
    }
    let command = super::at_home(&mut command)
        // It outlives Pinohub and its terminal
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = session_end::spawn(command).map_err(|e| e.to_string())?;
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
    fn a_process_is_known_also_after_its_program_was_replaced() {
        let exe = Path::new("/usr/bin/fixplor");
        assert!(runs(exe, exe));
        assert!(runs(Path::new("/usr/bin/fixplor (deleted)"), exe));
        assert!(runs(Path::new("/usr/bin/fixplor.dpkg-tmp (deleted)"), exe));
        assert!(!runs(Path::new("/usr/bin/fixplor-helper"), exe));
        assert!(!runs(
            Path::new("/home/a/fixplor/target/debug/fixplor"),
            exe
        ));
    }

    /// On a copy of `sleep` of its own, so that no other process of this user is touched.
    #[test]
    fn the_processes_of_a_program_are_found_and_ended() {
        let dir = std::env::temp_dir().join(format!("pinohub-running-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // /proc names the real path
        let dir = std::fs::canonicalize(dir).unwrap();
        // Named as the original: a coreutils built as one program tells what it is by its name
        let exe = dir.join("sleep");
        std::fs::copy("/bin/sleep", &exe).unwrap();
        // A test that forks meanwhile may still hold the copy open for writing
        let mut child = loop {
            match Command::new(&exe).arg("60").spawn() {
                Ok(child) => break child,
                Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => panic!("{e}"),
            }
        };
        let found = processes(&exe);
        assert_eq!(
            found.iter().map(|p| p.pid).collect::<Vec<_>>(),
            [child.id()]
        );

        // As dpkg does: the new file is renamed over the old one, and the process runs on
        std::fs::copy("/bin/sleep", dir.join("sleep.new")).unwrap();
        std::fs::rename(dir.join("sleep.new"), &exe).unwrap();
        assert_eq!(processes(&exe), found);

        // Collects it once it has ended, as the parent of an app would
        let ended = std::thread::spawn(move || child.wait());
        assert!(terminate(&found));
        ended.join().unwrap().unwrap();
        assert!(!terminate(&found), "nothing runs now");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_step_after_an_install_runs_the_program_of_the_deb() {
        let kakiume = super::super::catalog::by_id("kakiume").unwrap();
        let command = after_install_command(kakiume).unwrap();
        assert_eq!(command.get_program(), "/usr/bin/kakiume-tool");
    }
}
