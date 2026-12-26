//! Updating apps that may be running (development/installer.md). Their work is asked for, and the user once when an
//! update would interrupt it. On Windows an app quits before its installer and is opened again after it; on Linux it
//! starts again after dpkg. Pinohub restarts last.
//!
//! An app answers through tauri-kit's `tauri-plugin-update-restart`. One that does not (an older version) is known by
//! its processes: its own user's, of the installed program. A development build runs another program and is left alone.

use super::after_install::Notice;
use super::catalog::{self, Entry};
use super::{BatchItemResult, Failure, SELF_ID};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
#[cfg(any(windows, test))]
use tauri_plugin_update_restart::PrepareOutcome;
#[cfg(any(target_os = "linux", test))]
use tauri_plugin_update_restart::RestartOutcome;
use tauri_plugin_update_restart::{client, Status};

/// The work the user agreed to interrupt: app id -> the mark of its status then.
pub type Confirmed = HashMap<String, String>;

/// An app's work in progress, as the confirmation lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AppWork {
    pub id: String,
    pub name: String,
    pub work: Vec<String>,
    pub mark: String,
}

/// A process of an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// Linux: the device and inode of the program it runs, to know it again after the package replaced the file.
    #[cfg_attr(windows, allow(dead_code))]
    pub file: (u64, u64),
}

/// The kinds of work that go over Pinohub's tailnet: they are cut when Pinohub restarts.
const OVER_PINOHUB: [&str; 3] = ["call", "send", "transfer"];

/// What the flows ask of the PC (the tests put a script there).
pub trait Os {
    /// The installed program of the app; None when it is not installed.
    fn exe(&self, entry: &Entry) -> Option<PathBuf>;
    /// Asks the running app. It never starts one.
    fn status(&self, entry: &Entry) -> Result<Status, client::Error>;
    /// Pinohub's own state.
    fn own_status(&self) -> Option<Status>;
    /// Pinohub carries the tailnet now.
    fn tailnet(&self) -> bool;
    /// Asks the user to confirm interrupting the work; false: cancelled.
    fn ask(&self, apps: &[AppWork]) -> bool;
    /// This user's processes of the program.
    fn processes(&self, exe: &Path) -> Vec<Proc>;
    /// Starts the app; `hidden`: in the tray, without the window.
    fn launch(&self, entry: &'static Entry, hidden: bool);
    /// The app's own step after its install (`after_install`).
    fn after_install(&self, entry: &'static Entry) -> Option<Notice>;
    /// Keeps how the apps ended, for the next start of Pinohub or its next window, which shows it.
    fn keep_results(&self, results: &[BatchItemResult]);
}

#[cfg(any(windows, test))]
pub trait WindowsOs: Os {
    /// Runs the installer of the checked file to its end.
    fn install(&self, entry: &'static Entry, file: &Path) -> Result<(), Failure>;
    /// Asks the app to save and quit, and waits until it has.
    fn exit(&self, entry: &Entry, confirmed: Option<&str>) -> Result<client::Exit, client::Error>;
    /// Whether one of the processes shows a window.
    fn has_window(&self, processes: &[Proc]) -> bool;
    /// Pinohub saves and interrupts, before its installer.
    fn prepare(&self, confirmed: Option<&str>) -> Result<PrepareOutcome, String>;
    /// Pinohub's installer starts and Pinohub ends.
    fn install_self(&self, file: &Path) -> Result<(), Failure>;
    /// The installer did not start after `prepare`: Pinohub restarts as it was.
    fn abort(&self);
}

#[cfg(any(target_os = "linux", test))]
pub trait LinuxOs: Os {
    /// All the debs in one `pkexec dpkg -i`.
    fn install_debs(&self, items: &[(&'static Entry, &str, &Path)]) -> Vec<Result<(), Failure>>;
    /// Asks the app, whose program was replaced, to save and restart.
    fn restart(
        &self,
        entry: &Entry,
        confirmed: Option<&str>,
    ) -> Result<client::Restart, client::Error>;
    /// Ends those of the processes that still run; true when some did and all have ended.
    fn terminate(&self, processes: &[Proc]) -> bool;
    /// Pinohub saves and restarts, or does so once work that began meanwhile has ended.
    fn restart_self(&self, confirmed: Option<&str>) -> Result<RestartOutcome, String>;
    /// Removes what `keep_results` kept: Pinohub did not restart, and the screen has the results.
    fn forget_results(&self);
}

/// Whether two paths name one program.
pub fn same_program(a: &Path, b: &Path) -> bool {
    let clean = |path: &Path| {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let text = path.to_string_lossy();
        let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
        // Windows does not tell the cases of letters apart
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text.to_string()
        }
    };
    clean(a) == clean(b)
}

/// The app's answer, when what answers is the installed program.
fn asked(os: &impl Os, entry: &Entry) -> Option<Status> {
    let exe = os.exe(entry)?;
    os.status(entry)
        .ok()
        .filter(|status| same_program(&status.exe, &exe))
}

fn work(entry: &Entry, status: &Status) -> AppWork {
    AppWork {
        id: entry.id.into(),
        name: entry.name.into(),
        work: status.work.iter().map(|w| w.label.clone()).collect(),
        mark: status.mark.clone(),
    }
}

/// The work that updating `ids` would interrupt: of the running apps among them, of Pinohub itself, and, as Pinohub's
/// restart cuts its tailnet, the calls, sends and transfers of the other apps.
pub fn survey(os: &impl Os, ids: &[&str]) -> Vec<AppWork> {
    let own = ids.contains(&SELF_ID);
    let mut found = Vec::new();
    for entry in &catalog::ENTRIES {
        let status = if entry.id == SELF_ID {
            own.then(|| os.own_status()).flatten()
        } else if ids.contains(&entry.id) {
            asked(os, entry)
        } else if own && os.tailnet() {
            asked(os, entry).map(|mut status| {
                status
                    .work
                    .retain(|w| OVER_PINOHUB.contains(&w.kind.as_str()));
                status
            })
        } else {
            None
        };
        if let Some(status) = status.filter(|status| !status.work.is_empty()) {
            found.push(work(entry, &status));
        }
    }
    found
}

/// Asks once about the work that began since the confirmation. Returns what is left out: the apps whose work the user
/// did not agree to interrupt, and then Pinohub's own update too.
pub fn recheck(os: &impl Os, ids: &[&str], confirmed: &mut Confirmed) -> BTreeSet<String> {
    let new: Vec<AppWork> = survey(os, ids)
        .into_iter()
        .filter(|app| confirmed.get(&app.id) != Some(&app.mark))
        .collect();
    if new.is_empty() {
        return BTreeSet::new();
    }
    if os.ask(&new) {
        confirmed.extend(new.into_iter().map(|app| (app.id, app.mark)));
        return BTreeSet::new();
    }
    let own = ids.contains(&SELF_ID).then(|| SELF_ID.to_string());
    new.into_iter().map(|app| app.id).chain(own).collect()
}

/// Ends the running app before its installer. `Some(hidden)`: it ran (`hidden`: without a window), and is to be opened
/// again.
#[cfg(any(windows, test))]
fn quit(
    os: &impl WindowsOs,
    entry: &'static Entry,
    confirmed: &mut Confirmed,
) -> Result<Option<bool>, Failure> {
    while asked(os, entry).is_some() {
        match os.exit(entry, confirmed.get(entry.id).map(String::as_str)) {
            Ok(client::Exit::Exited(before)) => return Ok(Some(!before.window_visible)),
            // Work began since the confirmation
            Ok(client::Exit::Confirm(now)) => {
                if !os.ask(&[work(entry, &now)]) {
                    return Err(Failure::cancelled());
                }
                confirmed.insert(entry.id.into(), now.mark);
            }
            Err(client::Error::Refused { .. }) => return Err(Failure::busy()),
            // Also when what must not be lost cannot be saved
            Err(client::Error::StillRunning) => {
                return Err(Failure::install("アプリを終了できませんでした".into()))
            }
            // It answers no more: as an app without the mechanism
            Err(e) => {
                crate::diag::warn("apps", &format!("cannot ask {} to quit: {e}", entry.id));
                break;
            }
        }
    }
    // Without the mechanism: the installer ends it
    let processes = os
        .exe(entry)
        .map(|exe| os.processes(&exe))
        .unwrap_or_default();
    Ok((!processes.is_empty()).then(|| !os.has_window(&processes)))
}

/// Windows, another app than Pinohub: it quits (a running program cannot be replaced), the installer runs, and it is
/// opened again: the new version, or after an install that failed, the old one as it was.
#[cfg(any(windows, test))]
pub fn install_windows(
    os: &impl WindowsOs,
    entry: &'static Entry,
    file: &Path,
    confirmed: &mut Confirmed,
) -> Result<Option<Notice>, Failure> {
    let ran = quit(os, entry, confirmed)?;
    let done = os.install(entry, file).map(|()| os.after_install(entry));
    if let Some(hidden) = ran {
        // Not when it is still there (the installer could not end it, and changed nothing)
        if os
            .exe(entry)
            .is_some_and(|exe| os.processes(&exe).is_empty())
        {
            os.launch(entry, hidden && entry.tray);
        }
    }
    done
}

/// Windows, Pinohub's own: it saves and interrupts, then its installer starts and Pinohub ends. True: Pinohub is
/// ending or restarting (its new start shows the results).
#[cfg(any(windows, test))]
pub fn update_self(
    os: &impl WindowsOs,
    version: &str,
    file: &Path,
    confirmed: &mut Confirmed,
    results: &mut Vec<BatchItemResult>,
) -> bool {
    let prepared = loop {
        match os.prepare(confirmed.get(SELF_ID).map(String::as_str)) {
            Ok(PrepareOutcome::Ready) => break Ok(()),
            Ok(PrepareOutcome::Confirm { status }) => {
                let own = catalog::by_id(SELF_ID).map(|entry| work(entry, &status));
                if !own.is_some_and(|own| os.ask(&[own])) {
                    break Err(Failure::cancelled());
                }
                confirmed.insert(SELF_ID.into(), status.mark);
            }
            Ok(PrepareOutcome::Busy) => break Err(Failure::busy()),
            Err(e) => break Err(Failure::install(format!("保存できませんでした（{e}）"))),
        }
    };
    if let Err(failure) = prepared {
        results.push(BatchItemResult::err(SELF_ID, failure));
        return false;
    }
    // Kept before the installer starts: it ends Pinohub
    results.push(BatchItemResult::ok(SELF_ID, version.into()));
    os.keep_results(results);
    if let Err(failure) = os.install_self(file) {
        results.pop();
        results.push(BatchItemResult::err(SELF_ID, failure));
        os.keep_results(results);
        os.abort();
    }
    true
}

/// Linux, after an install: the app that runs the old version starts again.
#[cfg(any(target_os = "linux", test))]
fn reopen_linux(os: &impl LinuxOs, entry: &'static Entry, confirmed: &Confirmed, before: &[Proc]) {
    if asked(os, entry).is_some() {
        match os.restart(entry, confirmed.get(entry.id).map(String::as_str)) {
            // It restarts now, has by itself already, does once its work ends, or is restarting for its own update
            Ok(_) | Err(client::Error::Refused { .. }) => return,
            Err(e) => {
                crate::diag::warn("apps", &format!("cannot ask {} to restart: {e}", entry.id))
            }
        }
    }
    // Without the mechanism (an old version, or one that does not answer): what ran before is ended and started again
    if os.terminate(before) {
        os.launch(entry, false);
    }
}

/// Linux: restarts Pinohub for its own update. True: it restarts now. False: the screen gets the results; with work
/// that began after the password prompt, nothing is asked and Pinohub restarts by itself once that ends.
#[cfg(any(target_os = "linux", test))]
fn restart_pinohub(os: &impl LinuxOs, confirmed: &Confirmed, results: &[BatchItemResult]) -> bool {
    // The restarted Pinohub shows how it went
    os.keep_results(results);
    match os.restart_self(confirmed.get(SELF_ID).map(String::as_str)) {
        Ok(RestartOutcome::Restarting | RestartOutcome::Busy) => return true,
        Ok(RestartOutcome::Deferred { .. } | RestartOutcome::Confirm { .. }) => {}
        // It tries again by itself later
        Err(e) => crate::diag::warn("apps", &format!("cannot restart: {e}")),
    }
    os.forget_results();
    false
}

/// Linux: the debs in one go (the apps run on meanwhile), each app's own step, the running apps started again, and
/// last Pinohub's restart for its own update. True: Pinohub restarts.
#[cfg(any(target_os = "linux", test))]
pub fn install_linux(
    os: &impl LinuxOs,
    items: &[(&'static Entry, &str, &Path)],
    confirmed: &mut Confirmed,
    results: &mut Vec<BatchItemResult>,
) -> bool {
    let ids: Vec<&str> = items.iter().map(|(entry, ..)| entry.id).collect();
    let left_out = recheck(os, &ids, confirmed);
    let (items, cancelled): (Vec<_>, Vec<_>) = items
        .iter()
        .copied()
        .partition(|(entry, ..)| !left_out.contains(entry.id));
    results.extend(
        cancelled
            .into_iter()
            .map(|(entry, ..)| BatchItemResult::err(entry.id, Failure::cancelled())),
    );
    if items.is_empty() {
        return false;
    }
    // What runs the old versions, while it can still be told by its program
    let running: Vec<Vec<Proc>> = items
        .iter()
        .map(|(entry, ..)| match os.exe(entry) {
            Some(exe) if entry.id != SELF_ID => os.processes(&exe),
            _ => Vec::new(),
        })
        .collect();
    let outcomes: Vec<Result<Option<Notice>, Failure>> = os
        .install_debs(&items)
        .into_iter()
        .zip(&items)
        .map(|(outcome, &(entry, ..))| outcome.map(|()| os.after_install(entry)))
        .collect();
    for ((&(entry, version, _), outcome), before) in items.iter().zip(outcomes).zip(&running) {
        results.push(match outcome {
            Ok(notice) => {
                if entry.id != SELF_ID {
                    reopen_linux(os, entry, confirmed, before);
                }
                BatchItemResult::ok(entry.id, version.into()).with_notice(notice)
            }
            Err(failure) => BatchItemResult::err(entry.id, failure),
        });
    }
    results.iter().any(|r| r.id == SELF_ID && r.ok) && restart_pinohub(os, confirmed, results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use tauri_plugin_update_restart::Work;

    /// The PC as a script: what is asked of it, in order.
    #[derive(Default)]
    struct Script {
        calls: RefCell<Vec<String>>,
        /// The apps that run and answer.
        apps: RefCell<HashMap<&'static str, Status>>,
        /// The apps that run without the mechanism.
        old: RefCell<Vec<&'static str>>,
        /// The apps without a window.
        windowless: Vec<&'static str>,
        /// The app whose install fails.
        failing: &'static str,
        /// The app that does not quit.
        stuck: &'static str,
        /// The installer cannot end the old app.
        survives: bool,
        own: Option<Status>,
        tailnet: bool,
        /// The user's answers (yes once they run out).
        answers: RefCell<VecDeque<bool>>,
        no_installer: bool,
        restarts: RefCell<VecDeque<Result<RestartOutcome, String>>>,
        kept: Cell<usize>,
    }

    fn status(id: &str, work: &[(&str, &str)], mark: &str) -> Status {
        Status {
            app_id: id.into(),
            version: "1.0.0".into(),
            pid: 1,
            exe: PathBuf::from(format!("/nowhere/{id}")),
            window_visible: true,
            work: work
                .iter()
                .map(|(kind, label)| Work {
                    kind: (*kind).into(),
                    label: (*label).into(),
                })
                .collect(),
            mark: mark.into(),
            replaced: false,
            closing: false,
        }
    }

    fn running(apps: &[(&'static str, Status)]) -> RefCell<HashMap<&'static str, Status>> {
        RefCell::new(apps.iter().cloned().collect())
    }

    impl Script {
        fn say(&self, what: impl Into<String>) {
            self.calls.borrow_mut().push(what.into());
        }

        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut *self.calls.borrow_mut())
        }

        fn outcome(&self, entry: &Entry) -> Result<(), Failure> {
            if entry.id == self.failing {
                Err(Failure::install("no".into()))
            } else {
                Ok(())
            }
        }
    }

    impl Os for Script {
        fn exe(&self, entry: &Entry) -> Option<PathBuf> {
            Some(PathBuf::from(format!("/nowhere/{}", entry.id)))
        }
        fn status(&self, entry: &Entry) -> Result<Status, client::Error> {
            let apps = self.apps.borrow();
            apps.get(entry.id).cloned().ok_or(client::Error::NotRunning)
        }
        fn own_status(&self) -> Option<Status> {
            self.own.clone()
        }
        fn tailnet(&self) -> bool {
            self.tailnet
        }
        fn ask(&self, apps: &[AppWork]) -> bool {
            let listed: Vec<_> = apps
                .iter()
                .map(|a| format!("{}:{}", a.id, a.work.join("+")))
                .collect();
            self.say(format!("ask {}", listed.join(" ")));
            self.answers.borrow_mut().pop_front().unwrap_or(true)
        }
        fn processes(&self, exe: &Path) -> Vec<Proc> {
            let id = exe.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let runs = self.apps.borrow().contains_key(id) || self.old.borrow().contains(&id);
            let pid = catalog::ENTRIES.iter().position(|e| e.id == id);
            let proc = |pid| Proc {
                pid: pid as u32,
                file: (0, 0),
            };
            pid.filter(|_| runs).map(proc).into_iter().collect()
        }
        fn launch(&self, entry: &'static Entry, hidden: bool) {
            let hidden = if hidden { " hidden" } else { "" };
            self.say(format!("launch {}{hidden}", entry.id));
        }
        fn after_install(&self, entry: &'static Entry) -> Option<Notice> {
            self.say(format!("step {}", entry.id));
            None
        }
        fn keep_results(&self, results: &[BatchItemResult]) {
            self.kept.set(results.len());
            self.say("keep");
        }
    }

    impl WindowsOs for Script {
        fn install(&self, entry: &'static Entry, _: &Path) -> Result<(), Failure> {
            self.say(format!("install {}", entry.id));
            if !self.survives {
                self.old.borrow_mut().retain(|id| *id != entry.id);
            }
            self.outcome(entry)
        }
        /// As the plugin: it asks back while work is not confirmed.
        fn exit(
            &self,
            entry: &Entry,
            confirmed: Option<&str>,
        ) -> Result<client::Exit, client::Error> {
            self.say(format!("exit {} {}", entry.id, confirmed.unwrap_or("-")));
            if entry.id == self.stuck {
                return Err(client::Error::StillRunning);
            }
            let mut status = self.status(entry)?;
            if !status.work.is_empty() && confirmed != Some(&status.mark) {
                return Ok(client::Exit::Confirm(status));
            }
            self.apps.borrow_mut().remove(entry.id);
            status.window_visible = !self.windowless.contains(&entry.id);
            Ok(client::Exit::Exited(status))
        }
        fn has_window(&self, processes: &[Proc]) -> bool {
            processes.iter().any(|p| {
                !self
                    .windowless
                    .contains(&catalog::ENTRIES[p.pid as usize].id)
            })
        }
        fn prepare(&self, confirmed: Option<&str>) -> Result<PrepareOutcome, String> {
            self.say(format!("prepare {}", confirmed.unwrap_or("-")));
            Ok(match &self.own {
                Some(own) if !own.work.is_empty() && confirmed != Some(&own.mark) => {
                    PrepareOutcome::Confirm {
                        status: own.clone(),
                    }
                }
                _ => PrepareOutcome::Ready,
            })
        }
        fn install_self(&self, _: &Path) -> Result<(), Failure> {
            self.say("install_self");
            if self.no_installer {
                return Err(Failure::install("no installer".into()));
            }
            Ok(())
        }
        fn abort(&self) {
            self.say("abort");
        }
    }

    impl LinuxOs for Script {
        fn install_debs(
            &self,
            items: &[(&'static Entry, &str, &Path)],
        ) -> Vec<Result<(), Failure>> {
            let ids: Vec<_> = items.iter().map(|(e, ..)| e.id).collect();
            self.say(format!("install_debs {}", ids.join(" ")));
            items.iter().map(|(e, ..)| self.outcome(e)).collect()
        }
        fn restart(
            &self,
            entry: &Entry,
            confirmed: Option<&str>,
        ) -> Result<client::Restart, client::Error> {
            self.say(format!("restart {} {}", entry.id, confirmed.unwrap_or("-")));
            Ok(client::Restart::Restarting(self.status(entry)?))
        }
        fn terminate(&self, processes: &[Proc]) -> bool {
            if processes.is_empty() {
                return false;
            }
            let ids: Vec<_> = processes
                .iter()
                .map(|p| catalog::ENTRIES[p.pid as usize].id)
                .collect();
            self.say(format!("terminate {}", ids.join(" ")));
            true
        }
        fn restart_self(&self, confirmed: Option<&str>) -> Result<RestartOutcome, String> {
            self.say(format!("restart_self {}", confirmed.unwrap_or("-")));
            let next = self.restarts.borrow_mut().pop_front();
            next.unwrap_or(Ok(RestartOutcome::Restarting))
        }
        fn forget_results(&self) {
            self.say("forget");
        }
    }

    fn entry(id: &str) -> &'static Entry {
        catalog::by_id(id).unwrap()
    }

    const FILE: &str = "/nowhere/file";

    fn file() -> &'static Path {
        Path::new(FILE)
    }

    fn batch(ids: &[&str]) -> Vec<(&'static Entry, &'static str, &'static Path)> {
        ids.iter().map(|id| (entry(id), "9.9.9", file())).collect()
    }

    fn marks(marks: &[(&str, &str)]) -> Confirmed {
        marks
            .iter()
            .map(|(id, mark)| (id.to_string(), mark.to_string()))
            .collect()
    }

    fn ids_of(work: &[AppWork]) -> Vec<(&str, Vec<&str>)> {
        work.iter()
            .map(|a| (a.id.as_str(), a.work.iter().map(String::as_str).collect()))
            .collect()
    }

    #[test]
    fn only_the_work_that_an_update_would_interrupt_is_listed() {
        let os = Script {
            apps: running(&[
                (
                    "disnans",
                    status(
                        "disnans",
                        &[("call", "通話中"), ("unsaved", "未保存")],
                        "d:1",
                    ),
                ),
                (
                    "fixplor",
                    status("fixplor", &[("files", "ファイル操作中")], "f:1"),
                ),
                ("offsave", status("offsave", &[], "o:0")),
            ]),
            own: Some(status("pinohub", &[("display", "拡張画面の接続中")], "p:1")),
            tailnet: true,
            ..Default::default()
        };
        assert_eq!(
            ids_of(&survey(&os, &["fixplor", "offsave", "kakiume"])),
            [("fixplor", vec!["ファイル操作中"])]
        );
        // With Pinohub: its own work, and what of the others goes over its tailnet
        assert_eq!(
            ids_of(&survey(&os, &["pinohub"])),
            [
                ("pinohub", vec!["拡張画面の接続中"]),
                ("disnans", vec!["通話中"]),
            ]
        );
        let os = Script {
            tailnet: false,
            own: None,
            ..os
        };
        assert!(survey(&os, &["pinohub"]).is_empty());
    }

    #[test]
    fn a_development_build_is_not_listed_or_asked_to_quit() {
        let mut built = status("disnans", &[("call", "通話中")], "d:1");
        built.exe = PathBuf::from("/home/a/disnans/target/debug/disnans-app");
        let os = Script {
            apps: running(&[("disnans", built)]),
            ..Default::default()
        };
        assert!(survey(&os, &["disnans"]).is_empty());
        assert!(asked(&os, entry("disnans")).is_none());
    }

    #[test]
    fn work_that_began_since_the_confirmation_is_asked_once() {
        let os = Script {
            apps: running(&[
                ("disnans", status("disnans", &[("call", "通話中")], "d:2")),
                (
                    "fixplor",
                    status("fixplor", &[("files", "ファイル操作中")], "f:1"),
                ),
            ]),
            ..Default::default()
        };
        let ids = ["disnans", "fixplor", "pinohub"];
        // What was confirmed is not asked again
        let mut confirmed = marks(&[("disnans", "d:2"), ("fixplor", "f:1")]);
        assert!(recheck(&os, &ids, &mut confirmed).is_empty());
        assert!(os.calls().is_empty());

        let mut confirmed = marks(&[("fixplor", "f:1")]);
        assert!(recheck(&os, &ids, &mut confirmed).is_empty());
        assert_eq!(os.calls(), ["ask disnans:通話中"]);
        assert_eq!(confirmed["disnans"], "d:2");

        // Cancelled: not that app, and not Pinohub
        os.answers.borrow_mut().push_back(false);
        let left = recheck(&os, &ids, &mut Confirmed::new());
        assert_eq!(
            left.into_iter().collect::<Vec<_>>(),
            ["disnans", "fixplor", "pinohub"]
        );
    }

    #[test]
    fn windows_quits_the_app_installs_and_opens_it_as_it_was() {
        let os = Script {
            apps: running(&[("fixplor", status("fixplor", &[], "f:0"))]),
            windowless: vec!["fixplor"],
            ..Default::default()
        };
        assert!(install_windows(&os, entry("fixplor"), file(), &mut Confirmed::new()).is_ok());
        assert_eq!(
            os.calls(),
            [
                "exit fixplor -",
                "install fixplor",
                "step fixplor",
                "launch fixplor hidden",
            ]
        );
        // Not running: not opened
        assert!(install_windows(&os, entry("fixplor"), file(), &mut Confirmed::new()).is_ok());
        assert_eq!(os.calls(), ["install fixplor", "step fixplor"]);
        // An install that failed (a dismissed UAC prompt) opens the old version again
        let os = Script {
            apps: running(&[("kakiume", status("kakiume", &[], "k:0"))]),
            failing: "kakiume",
            ..Default::default()
        };
        assert!(install_windows(&os, entry("kakiume"), file(), &mut Confirmed::new()).is_err());
        assert_eq!(
            os.calls(),
            ["exit kakiume -", "install kakiume", "launch kakiume"]
        );
    }

    #[test]
    fn windows_asks_about_work_that_began_and_keeps_an_app_that_cannot_quit() {
        let call = || running(&[("disnans", status("disnans", &[("call", "通話中")], "d:1"))]);
        let os = Script {
            apps: call(),
            ..Default::default()
        };
        assert!(install_windows(&os, entry("disnans"), file(), &mut Confirmed::new()).is_ok());
        assert_eq!(
            os.calls(),
            [
                "exit disnans -",
                "ask disnans:通話中",
                "exit disnans d:1",
                "install disnans",
                "step disnans",
                "launch disnans",
            ]
        );
        let os = Script {
            apps: call(),
            ..Default::default()
        };
        os.answers.borrow_mut().push_back(false);
        let cancelled = install_windows(&os, entry("disnans"), file(), &mut Confirmed::new());
        assert_eq!(cancelled.err().map(|f| f.code), Some("cancelled"));
        assert_eq!(os.calls(), ["exit disnans -", "ask disnans:通話中"]);

        let os = Script {
            apps: call(),
            stuck: "disnans",
            ..Default::default()
        };
        assert!(install_windows(&os, entry("disnans"), file(), &mut Confirmed::new()).is_err());
        assert_eq!(os.calls(), ["exit disnans -"]);
    }

    #[test]
    fn windows_opens_an_old_version_again_as_far_as_it_can_tell() {
        // Without a window, and it can stay in the tray: hidden
        let os = Script {
            old: RefCell::new(vec!["disnans", "offsave"]),
            windowless: vec!["disnans", "offsave"],
            ..Default::default()
        };
        assert!(install_windows(&os, entry("disnans"), file(), &mut Confirmed::new()).is_ok());
        assert_eq!(
            os.calls(),
            ["install disnans", "step disnans", "launch disnans hidden"]
        );
        // An app without a tray is opened with its window
        assert!(install_windows(&os, entry("offsave"), file(), &mut Confirmed::new()).is_ok());
        assert_eq!(os.calls().last().unwrap(), "launch offsave");
        // The installer could not end it: it runs on, and is not opened twice
        let os = Script {
            old: RefCell::new(vec!["fixplor"]),
            failing: "fixplor",
            survives: true,
            ..Default::default()
        };
        assert!(install_windows(&os, entry("fixplor"), file(), &mut Confirmed::new()).is_err());
        assert_eq!(os.calls(), ["install fixplor"]);
    }

    #[test]
    fn windows_pinohub_saves_before_its_installer_and_restarts_when_that_does_not_start() {
        let own = || Some(status("pinohub", &[("send", "送信中")], "p:1"));
        let os = Script {
            own: own(),
            ..Default::default()
        };
        let mut results = Vec::new();
        let mut confirmed = marks(&[("pinohub", "p:1")]);
        assert!(update_self(
            &os,
            "9.9.9",
            file(),
            &mut confirmed,
            &mut results
        ));
        assert_eq!(os.calls(), ["prepare p:1", "keep", "install_self"]);
        assert!(results[0].ok);

        let os = Script {
            own: own(),
            no_installer: true,
            ..Default::default()
        };
        let mut results = Vec::new();
        assert!(update_self(
            &os,
            "9.9.9",
            file(),
            &mut Confirmed::new(),
            &mut results
        ));
        assert_eq!(
            os.calls(),
            [
                "prepare -",
                "ask pinohub:送信中",
                "prepare p:1",
                "keep",
                "install_self",
                "keep",
                "abort",
            ]
        );
        assert!(results.len() == 1 && !results[0].ok);

        let os = Script {
            own: own(),
            ..Default::default()
        };
        os.answers.borrow_mut().push_back(false);
        let mut results = Vec::new();
        assert!(!update_self(
            &os,
            "9.9.9",
            file(),
            &mut Confirmed::new(),
            &mut results
        ));
        assert_eq!(os.calls(), ["prepare -", "ask pinohub:送信中"]);
    }

    #[test]
    fn linux_starts_the_running_apps_again_after_dpkg_and_pinohub_last() {
        let os = Script {
            apps: running(&[("fixplor", status("fixplor", &[], "f:0"))]),
            old: RefCell::new(vec!["disnans"]),
            ..Default::default()
        };
        let mut results = Vec::new();
        let items = batch(&["disnans", "fixplor", "kakiume", SELF_ID]);
        assert!(install_linux(
            &os,
            &items,
            &mut Confirmed::new(),
            &mut results
        ));
        assert_eq!(
            os.calls(),
            [
                "install_debs disnans fixplor kakiume pinohub",
                "step disnans",
                "step fixplor",
                "step kakiume",
                "step pinohub",
                "terminate disnans",
                "launch disnans",
                "restart fixplor -",
                "keep",
                "restart_self -",
            ]
        );
        assert_eq!(os.kept.get(), 4);
        assert!(results.iter().all(|r| r.ok));
    }

    #[test]
    fn linux_leaves_an_app_whose_install_failed_and_still_restarts_pinohub() {
        let os = Script {
            old: RefCell::new(vec!["disnans"]),
            failing: "disnans",
            ..Default::default()
        };
        let mut results = Vec::new();
        let items = batch(&["disnans", SELF_ID]);
        assert!(install_linux(
            &os,
            &items,
            &mut Confirmed::new(),
            &mut results
        ));
        assert_eq!(
            os.calls(),
            [
                "install_debs disnans pinohub",
                "step pinohub",
                "keep",
                "restart_self -",
            ]
        );
        assert!(!results[0].ok && results[1].ok);
    }

    #[test]
    fn linux_installs_nothing_that_was_cancelled() {
        let os = Script {
            apps: running(&[("disnans", status("disnans", &[("call", "通話中")], "d:1"))]),
            ..Default::default()
        };
        os.answers.borrow_mut().push_back(false);
        let mut results = Vec::new();
        let items = batch(&["disnans", "fixplor", SELF_ID]);
        assert!(!install_linux(
            &os,
            &items,
            &mut Confirmed::new(),
            &mut results
        ));
        assert_eq!(
            os.calls(),
            ["ask disnans:通話中", "install_debs fixplor", "step fixplor"]
        );
        let codes: Vec<_> = results.iter().map(|r| r.code.as_deref()).collect();
        assert_eq!(codes, [Some("cancelled"), Some("cancelled"), None]);
    }

    #[test]
    fn linux_keeps_no_results_when_pinohub_does_not_restart_now() {
        // It could not save, or work began meanwhile (it then restarts once that ends)
        let deferred = RestartOutcome::Deferred {
            status: status("pinohub", &[("send", "送信中")], "p:1"),
        };
        for outcome in [Err("cannot save".to_string()), Ok(deferred)] {
            let os = Script {
                restarts: RefCell::new([outcome].into()),
                ..Default::default()
            };
            let mut results = Vec::new();
            let restarting =
                install_linux(&os, &batch(&[SELF_ID]), &mut Confirmed::new(), &mut results);
            assert!(!restarting);
            assert_eq!(
                os.calls(),
                [
                    "install_debs pinohub",
                    "step pinohub",
                    "keep",
                    "restart_self -",
                    "forget",
                ]
            );
        }
    }
}
