//! A device on USB as an extra screen of this PC (docs/display.md). Windows now; Wayland after.
//!
//! The steps are in `session` (Windows). This module keeps the state the screen shows and the three commands:
//! `display_status`, `display_start`, `display_stop`.
//!
//! - `protocol`: what goes over the USB cable (the Kotlin side is `display/DisplayProtocol.kt`)
//! - `options`: the size and the rate of the picture, as the user chose them
//! - `touch`, `inject`: the touches of the device as the PC's mouse
//! - `encoder`: ffmpeg's arguments; `tools`: adb and ffmpeg, taken at the first use; `adb`
//! - `vdd`: the virtual monitor (the Virtual Display Driver)

// What is only for Windows (the session and what it uses) is not used on another OS
#![cfg_attr(not(windows), allow(dead_code))]

mod adb;
mod encoder;
mod inject;
mod options;
mod protocol;
#[cfg(windows)]
mod session;
mod tools;
mod touch;
mod vdd;

use options::Options as Chosen;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::State;
use tokio::sync::watch;

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the session tells while it goes.
pub enum Update {
    /// What it is doing (the screen shows it as it is).
    Step(String),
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
}

impl Status {
    fn new(state: &'static str, message: impl Into<String>) -> Self {
        Self {
            supported: cfg!(windows),
            state,
            message: message.into(),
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
        }
    }

    pub fn status(&self) -> Status {
        self.inner.lock().unwrap().status.clone()
    }

    fn set(&self, generation: u64, status: Status) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation == generation {
            inner.status = status;
        }
    }

    /// Starts a session; nothing happens when one is going.
    #[cfg(windows)]
    pub fn start(&self) {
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
        tauri::async_runtime::spawn(async move {
            let report: session::Report = {
                let display = display.clone();
                Arc::new(move |update| match update {
                    Update::Step(text) => display.set(generation, Status::new("preparing", text)),
                    Update::Running(device) => {
                        display.set(generation, Status::new("running", device))
                    }
                })
            };
            // Stopping drops the session, which undoes what it set up
            let result = tokio::select! {
                result = session::run(report) => Some(result),
                _ = stopped.changed() => None,
            };
            let status = match result {
                Some(Err(message)) => {
                    eprintln!("display: {message}");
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

#[tauri::command]
pub fn display_start(display: State<'_, Display>) {
    display.start();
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

#[tauri::command]
pub fn display_set_options(options: Chosen) -> Result<(), String> {
    options.save()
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
