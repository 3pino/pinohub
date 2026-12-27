//! A device on USB as an extra screen of this PC (development/display.md). Windows now; Wayland after.
//!
//! The steps are in `session` (Windows). This module keeps the state the screen shows and the commands:
//! `display_status`, `display_start`, `display_stop`, `display_options`, `display_dialog_requested`.
//!
//! - `protocol`: what goes over the USB cable (the Kotlin side is `display/DisplayProtocol.kt`)
//! - `options`: the size and the rate of the picture, as the user chose them
//! - `touch`, `inject`: the touches of the device as the PC's mouse
//! - `settle`, `repaint`: the last picture of a change is made again until it is sharp
//! - `measure`, `measure_run`, `canvas`: the measurement of the delay that a beta takes by itself
//! - `encoder`: ffmpeg's arguments; `tools`: adb and ffmpeg, taken at the first use; `adb`
//! - `vdd`: the virtual monitor (the Virtual Display Driver)
//! - `usb`, `offer`, `toast`: the question, when a device with USB debugging is joined, whether it is to be the
//!   extra screen (on this PC: a toast; on the device: a notification)
//! - `control`: the line the device uses to ask this PC to start, from its own dialog
//! - `log`: `display.log`; `desktop`: whether the desktop answers, while it is used and after; `diagnose`: the
//!   report's part about the extra screen

// What is only for Windows (the session and what it uses) is not used on another OS
#![cfg_attr(not(windows), allow(dead_code))]

mod adb;
#[cfg(windows)]
mod canvas;
mod control;
mod desktop;
pub mod diagnose;
mod encoder;
mod inject;
pub(crate) mod log;
mod measure;
#[cfg(windows)]
mod measure_run;
mod offer;
mod options;
mod protocol;
#[cfg(windows)]
mod repaint;
#[cfg(windows)]
mod session;
mod settle;
#[cfg(windows)]
mod toast;
mod tools;
mod touch;
mod usb;
pub(crate) mod vdd;

use options::Options as Chosen;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::watch;

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the session tells while it goes.
pub enum Update {
    /// What it is doing (the screen shows it as it is).
    Step(String),
    /// How far the preparing has come, 0 to 100.
    Progress(u8),
    /// The device is the PC's screen now.
    Running(String),
}

/// What the screen shows.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// This PC can do it (Windows).
    pub supported: bool,
    /// `off`, `preparing`, `running`, `error`.
    pub state: &'static str,
    /// `preparing`: the step; `running`: the device; `error`: why.
    pub message: String,
    /// `preparing`: how far it has come, 0 to 100 (`running`: 100).
    pub progress: u8,
    /// The addresses, on the tailnet, of the devices that are on the cable and have said who they are: the lists of
    /// devices show the button for an extra screen on those only.
    pub joined: Vec<String>,
}

impl Status {
    fn new(state: &'static str, message: impl Into<String>) -> Self {
        Self {
            supported: cfg!(windows),
            state,
            message: message.into(),
            progress: if state == "running" { 100 } else { 0 },
            joined: Vec::new(),
        }
    }
}

struct Inner {
    status: Status,
    /// Ends the session that is going (it is dropped with the sender).
    stop: Option<watch::Sender<bool>>,
    /// Which session the status belongs to: a late end of an old one does not overwrite a new one.
    generation: u64,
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
            })),
            joined: control::Joined::default(),
            app: Arc::default(),
        }
    }

    pub fn status(&self) -> Status {
        let mut status = self.inner.lock().unwrap().status.clone();
        status.joined = self.joined.addresses();
        status
    }

    /// The devices that said, over their line, that they are on the cable.
    fn joined(&self) -> &control::Joined {
        &self.joined
    }

    fn set(&self, generation: u64, status: Status) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation == generation {
            inner.status = status;
        }
    }

    /// What the session says on its way. A bar does not go back while it prepares.
    fn apply(&self, generation: u64, update: Update) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation != generation {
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
        }
    }

    /// Starts a session with the options (saved: they are what the next dialog shows); nothing happens when one is
    /// going.
    pub fn start_with(&self, options: Chosen) -> Result<(), String> {
        options.save()?;
        self.start();
        Ok(())
    }

    /// Starts a session; nothing happens when one is going.
    #[cfg(windows)]
    pub fn start(&self) {
        // The question whether to start is answered
        toast::hide();
        let (stop, mut stopped) = watch::channel(false);
        let generation = {
            let mut inner = self.inner.lock().unwrap();
            if inner.stop.is_some() {
                return;
            }
            inner.generation += 1;
            inner.stop = Some(stop);
            inner.status = Status::new("preparing", "準備中");
            inner.generation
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
                result = session::run(report) => Some(result),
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
            let mut inner = display.inner.lock().unwrap();
            if inner.generation == generation {
                inner.status = status;
                inner.stop = None;
            }
        });
    }

    #[cfg(not(windows))]
    pub fn start(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.status = Status::new("error", "この OS では使用できません");
    }

    /// Ends the session that is going. The screen shows `off` when it is over.
    pub fn stop(&self) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(stop) = inner.stop.take() {
            let _ = stop.send(true);
            // The status is final now: the session's end must not bring the old one back
            inner.generation += 1;
            inner.status = Status::new("off", "");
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

#[tauri::command]
pub fn display_status(display: State<'_, Display>) -> Status {
    display.status()
}

/// Starts a use. `options`, when given, are what the use is made with (and what the next dialog shows).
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

/// The line for the device's dialog, and (Windows) the question when a device is joined.
pub fn start_background(app: &AppHandle, display: Display) {
    let _ = display.app.set(app.clone());
    #[cfg(windows)]
    {
        use tauri::Manager;
        // This PC's address on the tailnet: the device is told, to know which of its devices is this PC
        let tunnel = app
            .try_state::<crate::tunnel::Tunnel>()
            .map(|t| t.inner().clone());
        let own: control::Own = Arc::new(move || {
            tunnel
                .as_ref()
                .map(|t| t.status().self_ip)
                .filter(|ip| !ip.is_empty())
                .into_iter()
                .collect()
        });
        let control_port = control::start(display, own);
        offer::watch(app.clone(), control_port);
    }
}

#[tauri::command]
pub fn display_stop(display: State<'_, Display>) {
    display.stop();
}

/// What the user chose for the picture; it is used when the next use starts.
#[tauri::command]
pub fn display_options() -> Chosen {
    Chosen::read()
}

/// What a screen shows of an error: the first line, short (adb can say a whole stack trace).
#[cfg_attr(not(windows), allow(dead_code))]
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
        assert_eq!(display.status().supported, cfg!(windows));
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
        // Another use's word is not heard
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
        // The session ends later and reports with its own generation: nothing changes
        display.set(1, Status::new("error", "late"));
        assert_eq!(display.status().state, "off");
    }
}
