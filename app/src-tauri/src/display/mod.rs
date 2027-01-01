//! A device on USB as an extra screen of this PC (development/display.md): on Windows, and on KDE Plasma 6
//! (Wayland). Other Linux desktops are not supported (`supported`).

// What is of one OS only is not used on the other
#![cfg_attr(not(windows), allow(dead_code))]

mod adb;
#[cfg(windows)]
mod canvas;
mod control;
mod delay;
mod desktop;
pub mod diagnose;
mod encoder;
mod inject;
mod input_log;
#[cfg(target_os = "linux")]
mod linux;
pub(crate) mod log;
mod measure;
#[cfg(windows)]
mod measure_run;
mod offer;
mod options;
mod pen;
mod protocol;
#[cfg(windows)]
mod repaint;
mod session;
mod settle;
#[cfg(windows)]
mod toast;
mod tools;
mod touch;
mod usb;
pub(crate) mod vdd;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as host;
#[cfg(target_os = "linux")]
pub(crate) use linux::monitor_process;
#[cfg(windows)]
use windows as host;

use options::Options as Chosen;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::watch;

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn supported() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        linux::supported()
    }
}

/// Ends the adb server which a run left running from `tools` (Windows: it keeps the files there open).
pub(crate) fn kill_left_adb(tools: &std::path::Path) {
    let exe = tools::adb_exe(&tools.join("display"));
    if exe.is_file() {
        adb::Adb::new(&exe).kill_server();
    }
}

pub enum Update {
    /// Shown to the user as it is.
    Step(String),
    /// 0 to 100.
    Progress(u8),
    Running(String),
    Diagnosis(Diagnosed),
}

pub enum Diagnosed {
    Running,
    Done,
    Cancelled,
    Failed(&'static str),
}

/// From the commands to the session that goes.
#[derive(Default)]
pub struct Asking {
    pub asked: tokio::sync::Notify,
    pub cancel: AtomicBool,
    /// The use was made for the diagnosis: it ends with it.
    pub own_use: AtomicBool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub supported: bool,
    /// Only on a PC which cannot: a device with USB debugging is on the cable.
    pub cabled: bool,
    /// The pen of the device can be a pen on this PC once the user allows it (`display_pen_permit`).
    pub pen_permit: bool,
    /// `off`, `preparing`, `running`, `error`.
    pub state: &'static str,
    /// `preparing`: the step; `running`: the device; `error`: why.
    pub message: String,
    /// `preparing`: how far it has come, 0 to 100 (`running`: 100).
    pub progress: u8,
    /// Addresses on the tailnet of the devices that are on the cable and have said who they are.
    pub joined: Vec<String>,
    pub diagnosable: bool,
    /// `off`, `preparing` (the use is being made ready), `running`, `done`, `error`.
    pub diagnosis: &'static str,
    pub diagnosis_error: String,
}

impl Status {
    fn new(state: &'static str, message: impl Into<String>) -> Self {
        Self {
            supported: supported(),
            cabled: false,
            pen_permit: false,
            state,
            message: message.into(),
            progress: if state == "running" { 100 } else { 0 },
            joined: Vec::new(),
            // The measurement is made of Windows parts (`measure_run`, `canvas`)
            diagnosable: cfg!(windows),
            diagnosis: "off",
            diagnosis_error: String::new(),
        }
    }
}

struct Inner {
    status: Status,
    /// Ends the session that is going (it is dropped with the sender).
    stop: Option<watch::Sender<bool>>,
    /// Which session the status belongs to: a late end of an old one does not overwrite a new one.
    generation: u64,
    /// The state of the diagnosis and why it failed (apart from `status`, which the session replaces as it goes).
    diagnosis: (&'static str, String),
    asking: Arc<Asking>,
}

impl Inner {
    fn diagnosing(&self) -> bool {
        matches!(self.diagnosis.0, "preparing" | "running")
    }

    fn diagnosed(&mut self, state: &'static str, why: impl Into<String>) {
        self.diagnosis = (state, why.into());
    }
}

#[derive(Clone)]
pub struct Display {
    inner: Arc<Mutex<Inner>>,
    joined: control::Joined,
    /// Where a session is registered as work in progress (none in the tests).
    app: Arc<OnceLock<AppHandle>>,
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Display {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                status: Status::new("off", ""),
                stop: None,
                generation: 0,
                diagnosis: ("off", String::new()),
                asking: Arc::default(),
            })),
            joined: control::Joined::default(),
            app: Arc::default(),
        }
    }

    pub fn status(&self) -> Status {
        let mut status = {
            let inner = self.inner.lock().unwrap();
            let mut status = inner.status.clone();
            status.diagnosis = inner.diagnosis.0;
            status.diagnosis_error.clone_from(&inner.diagnosis.1);
            status
        };
        status.joined = self.joined.addresses();
        #[cfg(target_os = "linux")]
        {
            status.cabled = !status.supported && !usb::adb_interfaces().is_empty();
            status.pen_permit = status.supported && !linux::pen_allowed();
        }
        status
    }

    fn joined(&self) -> &control::Joined {
        &self.joined
    }

    fn set(&self, generation: u64, status: Status) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation == generation {
            inner.status = status;
        }
    }

    /// A bar does not go back while it prepares.
    fn apply(&self, generation: u64, update: Update) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation != generation {
            return;
        }
        if let Update::Diagnosis(diagnosed) = update {
            match diagnosed {
                Diagnosed::Running => inner.diagnosed("running", ""),
                Diagnosed::Done => inner.diagnosed("done", ""),
                Diagnosed::Cancelled => inner.diagnosed("off", ""),
                Diagnosed::Failed(why) => inner.diagnosed("error", why),
            }
            return;
        }
        let status = &mut inner.status;
        match update {
            Update::Step(text) => {
                status.state = "preparing";
                status.message = text;
            }
            Update::Progress(percent) => {
                if status.state == "preparing" {
                    status.progress = status.progress.max(percent.min(100));
                }
            }
            Update::Running(device) => *status = Status::new("running", device),
            // Taken above
            Update::Diagnosis(_) => {}
        }
    }

    /// A use made for the diagnosis ends with it.
    pub fn diagnose(&self) {
        let own = self.inner.lock().unwrap().stop.is_none();
        if own {
            self.start();
        }
        let mut inner = self.inner.lock().unwrap();
        if inner.diagnosing() {
            return;
        }
        if inner.stop.is_none() {
            // It could not even start
            let why = inner.status.message.clone();
            inner.diagnosed("error", why);
            return;
        }
        inner.diagnosed("preparing", "");
        inner.asking.cancel.store(false, Ordering::SeqCst);
        inner.asking.own_use.store(own, Ordering::SeqCst);
        inner.asking.asked.notify_one();
    }

    /// The use that was made for the diagnosis ends too.
    pub fn diagnose_stop(&self) {
        let end_use = {
            let mut inner = self.inner.lock().unwrap();
            if !inner.diagnosing() {
                return;
            }
            inner.asking.cancel.store(true, Ordering::SeqCst);
            // While it runs, the session says when it has stopped
            let waiting = inner.diagnosis.0 == "preparing";
            if waiting {
                inner.diagnosed("off", "");
            }
            waiting && inner.asking.own_use.load(Ordering::SeqCst)
        };
        if end_use {
            self.stop();
        }
    }

    /// The options are saved: the next dialog shows them. Nothing happens when a session is going.
    pub fn start_with(&self, options: Chosen) -> Result<(), String> {
        options.save()?;
        self.start();
        Ok(())
    }

    /// Nothing happens when a session is going.
    pub fn start(&self) {
        if !supported() {
            self.inner.lock().unwrap().status = Status::new("error", "未対応");
            return;
        }
        // The question whether to start is answered
        offer::answered();
        let (stop, mut stopped) = watch::channel(false);
        let (generation, asking) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.stop.is_some() {
                return;
            }
            inner.generation += 1;
            inner.stop = Some(stop);
            inner.status = Status::new("preparing", "準備中");
            inner.diagnosed("off", "");
            inner.asking = Arc::default();
            (inner.generation, inner.asking.clone())
        };
        let display = self.clone();
        // An update asks before it ends the use
        let work = self.app.get().map(|app| {
            use tauri_plugin_update_restart::{UpdateRestartExt, WorkKind};
            app.update_restart().begin(WorkKind::Display)
        });
        tauri::async_runtime::spawn(async move {
            let _work = work;
            let report: session::Report = {
                let display = display.clone();
                Arc::new(move |update| display.apply(generation, update))
            };
            // Stopping drops the session, which undoes what it set up
            let result = tokio::select! {
                result = session::run(report, asking) => Some(result),
                _ = stopped.changed() => {
                    log::line("stopped on this PC (the dialog, or the app ends)");
                    None
                }
            };
            let status = match result {
                Some(Err(message)) => {
                    log::line(&format!("the use ended with an error: {message}"));
                    Status::new("error", one_line(&message))
                }
                _ => Status::new("off", ""),
            };
            display.ended(generation, status);
        });
    }

    fn ended(&self, generation: u64, status: Status) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation != generation {
            return;
        }
        // A diagnosis that the session did not finish
        if inner.diagnosing() {
            let why = if status.state == "error" {
                status.message.clone()
            } else {
                "デバイスとの接続が切れました".to_string()
            };
            inner.diagnosed("error", why);
        }
        inner.status = status;
        inner.stop = None;
    }

    pub fn stop(&self) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(stop) = inner.stop.take() {
            let _ = stop.send(true);
            // The status is final now: the session's end must not bring the old one back
            inner.generation += 1;
            inner.status = Status::new("off", "");
            if inner.diagnosing() {
                inner.diagnosed("off", "");
            }
        }
    }

    /// The app is ending: the monitor must not stay.
    pub fn stop_now(&self) {
        let going = self.inner.lock().unwrap().stop.is_some();
        self.stop();
        #[cfg(windows)]
        if going {
            vdd::close();
        }
        #[cfg(not(windows))]
        let _ = going;
    }
}

/// For `session_end_test.rs`: the ways of the extra screen that start a process, after Windows asked whether the
/// session may end.
#[cfg(all(test, windows))]
pub(crate) fn everything_that_starts_a_process() {
    let display = Display::new();
    display.inner.lock().unwrap().stop = Some(watch::channel(false).0);
    display.stop_now();
    let adb = adb::Adb::new(std::path::Path::new(r"C:\no-such-folder\adb.exe"));
    assert!(adb
        .devices()
        .is_err_and(|why| why.contains("session is ending")));
    adb.kill_server();
}

#[tauri::command]
pub fn display_status(display: State<'_, Display>) -> Status {
    display.status()
}

/// `options` are also what the next dialog shows.
#[tauri::command]
pub fn display_start(display: State<'_, Display>, options: Option<Chosen>) -> Result<(), String> {
    match options {
        Some(options) => display.start_with(options),
        None => {
            display.start();
            Ok(())
        }
    }
}

#[tauri::command]
pub fn display_diagnose(display: State<'_, Display>) {
    display.diagnose();
}

#[tauri::command]
pub fn display_diagnose_stop(display: State<'_, Display>) {
    display.diagnose_stop();
}

/// The user answered the toast: the dialog is to be opened. The window may not be there yet (it is made again
/// when it was closed), so this is kept for the window that comes to ask, and the one that is there is told.
static DIALOG_REQUESTED: AtomicBool = AtomicBool::new(false);

pub const DIALOG_EVENT: &str = "pinohub://display-dialog";

pub fn request_dialog(app: &AppHandle) {
    DIALOG_REQUESTED.store(true, Ordering::SeqCst);
    crate::tray::open_window(app);
    let _ = app.emit(DIALOG_EVENT, ());
}

#[derive(Serialize)]
pub struct Requested {
    requested: bool,
}

/// Whether the dialog was asked for since the last time (once).
#[tauri::command]
pub fn display_dialog_requested() -> Requested {
    Requested {
        requested: DIALOG_REQUESTED.swap(false, Ordering::SeqCst),
    }
}

pub fn start_background(app: &AppHandle, display: Display) {
    use tauri::Manager;
    let _ = display.app.set(app.clone());
    let tunnel = app
        .try_state::<crate::tunnel::Tunnel>()
        .map(|t| t.inner().clone());
    // Asked off the main thread: a Linux desktop is asked what it gives the app
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("pinohub-display".into())
        .spawn(move || {
            if !supported() {
                return;
            }
            // This PC's address on the tailnet: the device is told, to know which of its devices is this PC
            let own: control::Own = Arc::new(move || {
                tunnel
                    .as_ref()
                    .map(|t| t.status().self_ip)
                    .filter(|ip| !ip.is_empty())
                    .into_iter()
                    .collect()
            });
            let control_port = control::start(display, own);
            offer::watch(app, control_port);
        });
}

/// Blocks: on Linux the desktop asks for the password.
#[tauri::command]
pub async fn display_pen_permit() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        session::blocking(linux::permit_pen).await?
    }
    #[cfg(windows)]
    {
        Err("この OS では不要です".to_string())
    }
}

#[tauri::command]
pub fn display_stop(display: State<'_, Display>) {
    display.stop();
}

/// 120 Hz is a choice when the device on USB shows it, or there is none to ask (adb is not taken for the question).
#[tauri::command]
pub async fn display_options() -> options::Choices {
    let screen = session::blocking(|| {
        let exe = tools::adb_exe(&tools::dir()?);
        exe.exists()
            .then(|| adb::Adb::new(&exe).fastest_hz())
            .flatten()
    })
    .await
    .ok()
    .flatten();
    options::Choices {
        options: Chosen::read(),
        fast: screen.is_none_or(|hz| hz >= options::FAST),
    }
}

/// The first line, short: adb can say a whole stack trace.
fn one_line(message: &str) -> String {
    let line = message.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let line = line.trim();
    if line.chars().count() > 100 {
        let cut: String = line.chars().take(100).collect();
        format!("{cut}…")
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_shows_its_first_line_only() {
        assert_eq!(one_line("\nfailed\n  at a.b(C.java:1)"), "failed");
        assert_eq!(one_line(&"x".repeat(200)).chars().count(), 101);
        assert_eq!(one_line(""), "");
    }

    #[test]
    fn it_is_off_until_started() {
        let display = Display::new();
        assert_eq!(display.status().state, "off");
        assert_eq!(display.status().supported, supported());
    }

    #[test]
    fn the_bar_goes_forward_while_it_prepares_and_is_full_when_it_runs() {
        let display = Display::new();
        display.inner.lock().unwrap().generation = 1;
        display.apply(1, Update::Step("adb を準備中".into()));
        display.apply(1, Update::Progress(40));
        display.apply(1, Update::Progress(10));
        let status = display.status();
        assert_eq!((status.state, status.progress), ("preparing", 40));
        assert_eq!(status.message, "adb を準備中");
        display.apply(0, Update::Progress(90));
        assert_eq!(display.status().progress, 40);
        display.apply(1, Update::Running("device".into()));
        let status = display.status();
        assert_eq!((status.state, status.progress), ("running", 100));
        assert_eq!(status.message, "device");
    }

    #[test]
    fn a_late_end_does_not_overwrite_a_newer_status() {
        let display = Display::new();
        display.inner.lock().unwrap().generation = 2;
        display.set(1, Status::new("error", "old"));
        assert_eq!(display.status().state, "off");
        display.set(2, Status::new("running", "device"));
        assert_eq!(display.status().state, "running");
    }

    fn going() -> (Display, watch::Receiver<bool>) {
        let display = Display::new();
        let (stop, stopped) = watch::channel(false);
        {
            let mut inner = display.inner.lock().unwrap();
            inner.stop = Some(stop);
            inner.generation = 1;
            inner.status = Status::new("running", "device");
        }
        (display, stopped)
    }

    #[test]
    fn the_diagnosis_is_told_apart_from_the_use() {
        let (display, stopped) = going();
        display.diagnose();
        assert_eq!(display.status().diagnosis, "preparing");
        display.apply(1, Update::Diagnosis(Diagnosed::Running));
        display.apply(1, Update::Running("device".into()));
        let status = display.status();
        assert_eq!((status.state, status.diagnosis), ("running", "running"));
        display.apply(1, Update::Diagnosis(Diagnosed::Failed("why")));
        let status = display.status();
        assert_eq!(
            (status.diagnosis, status.diagnosis_error.as_str()),
            ("error", "why")
        );
        display.diagnose();
        display.apply(1, Update::Diagnosis(Diagnosed::Done));
        assert_eq!(display.status().diagnosis, "done");
        assert!(!*stopped.borrow());
    }

    #[test]
    fn stopping_a_diagnosis_ends_the_use_only_when_it_was_made_for_it() {
        let (display, stopped) = going();
        display.diagnose();
        display.diagnose_stop();
        assert_eq!(display.status().diagnosis, "off");
        assert!(!*stopped.borrow());

        display.diagnose();
        display.apply(1, Update::Diagnosis(Diagnosed::Running));
        display.diagnose_stop();
        // The session says when it has stopped
        assert_eq!(display.status().diagnosis, "running");
        display.apply(1, Update::Diagnosis(Diagnosed::Cancelled));
        assert_eq!(display.status().diagnosis, "off");
        assert!(!*stopped.borrow());

        let (display, stopped) = going();
        display.diagnose();
        display
            .inner
            .lock()
            .unwrap()
            .asking
            .own_use
            .store(true, Ordering::SeqCst);
        display.diagnose_stop();
        assert!(*stopped.borrow());
        assert_eq!(display.status().state, "off");
    }

    #[test]
    fn a_use_that_ends_takes_the_diagnosis_with_it() {
        let (display, _stopped) = going();
        display.diagnose();
        display.ended(1, Status::new("off", ""));
        let status = display.status();
        assert_eq!(
            (status.diagnosis, status.diagnosis_error.as_str()),
            ("error", "デバイスとの接続が切れました")
        );
        let (display, _stopped) = going();
        display.diagnose();
        display.stop();
        assert_eq!(display.status().diagnosis, "off");
    }

    #[test]
    fn stopping_when_nothing_goes_changes_nothing() {
        let display = Display::new();
        display.stop();
        assert_eq!(display.status().state, "off");
    }

    #[test]
    fn stopping_ends_the_session_and_makes_the_status_final() {
        let display = Display::new();
        let (stop, stopped) = watch::channel(false);
        {
            let mut inner = display.inner.lock().unwrap();
            inner.stop = Some(stop);
            inner.generation = 1;
            inner.status = Status::new("running", "device");
        }
        display.stop();
        assert!(*stopped.borrow());
        assert_eq!(display.status().state, "off");
        display.set(1, Status::new("error", "late"));
        assert_eq!(display.status().state, "off");
    }
}
