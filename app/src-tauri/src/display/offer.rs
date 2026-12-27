//! Asking whether a device that was just joined is to be the extra screen. When a device with USB debugging is
//! joined to this PC (it has an ADB interface: [`super::usb`]):
//!
//! - this PC shows a toast ([`super::toast`]; a notification on Linux); a click opens the dialog
//!   ([`super::request_dialog`])
//! - the device gets a notification: this PC makes its control port ([`super::control`]) reachable on the device with
//!   `adb reverse` and tells Pinohub there with `adb shell am broadcast`; Pinohub posts the notification, and the
//!   dialog of the device asks this PC over that port
//!
//! A device that was joined before Pinohub began here gets the port too, without a notification (and without the
//! toast): the dialog of the device needs the line.
//!
//! The toast goes when the cable is taken out, or when a use starts. The device's notification goes with the line
//! to this PC (the device sees it end).

#[cfg(target_os = "linux")]
use super::linux::notify as question;
#[cfg(windows)]
use super::toast as question;

use super::adb::Adb;
use super::{tools, usb, Display};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// How often the interfaces are looked at.
const LOOK: Duration = Duration::from_millis(1500);

/// How long the device may take to be ready (adb sees it a moment after the OS does; it may ask to allow this PC).
const DEVICE_READY: Duration = Duration::from_secs(25);

/// Watches for devices joined and taken out.
pub fn watch(app: AppHandle, control_port: Option<u16>) {
    let _ = std::thread::Builder::new()
        .name("pinohub-usb-watch".into())
        .spawn(move || {
            let mut before = usb::adb_interfaces();
            if !before.is_empty() {
                // No question for what was joined already; adb is not taken for it either
                tell_in_background(control_port, false, false);
            }
            loop {
                std::thread::sleep(LOOK);
                let now = usb::adb_interfaces();
                match usb::change(&before, &now) {
                    usb::Change::Arrived => arrived(&app, control_port),
                    usb::Change::Gone => gone(),
                    usb::Change::Nothing => {}
                }
                before = now;
            }
        });
}

fn arrived(app: &AppHandle, control_port: Option<u16>) {
    super::log::line("a device with USB debugging was joined");
    // A use that goes (or is being made) has answered the question already
    let busy = app
        .try_state::<Display>()
        .is_some_and(|d| matches!(d.status().state, "preparing" | "running"));
    if busy {
        return;
    }
    question::show(app);
    tell_in_background(control_port, true, true);
}

fn gone() {
    super::log::line("the last device with USB debugging was taken out");
    answered();
}

/// The question is answered (or there is nothing to ask of): what asked goes.
pub fn answered() {
    question::hide();
}

fn tell_in_background(control_port: Option<u16>, notify: bool, take_adb: bool) {
    let Some(port) = control_port else { return };
    let _ = std::thread::Builder::new()
        .name("pinohub-offer".into())
        .spawn(move || {
            if let Err(why) = tell_device(port, notify, take_adb) {
                super::log::line(&format!("the device was not told: {why}"));
            }
        });
}

/// Makes the control port reachable on the device and tells Pinohub there. Blocks.
fn tell_device(port: u16, notify: bool, take_adb: bool) -> Result<(), String> {
    let exe = if take_adb {
        tauri::async_runtime::block_on(tools::ensure_adb(|_| {}))?
    } else {
        let dir = tools::dir().ok_or("no place for adb")?;
        let exe = tools::adb_exe(&dir);
        if !exe.exists() {
            return Err("adb is not taken yet".to_string());
        }
        exe
    };
    let adb = Adb::new(&exe);
    let until = Instant::now() + DEVICE_READY;
    loop {
        // An error here is adb that did not answer: it was ended, and the next command starts it again
        if let Some(device) = adb
            .devices()
            .ok()
            .and_then(|devices| devices.into_iter().find(|d| d.state == "device"))
        {
            return adb.offer(&device.serial, port, notify);
        }
        if Instant::now() >= until {
            return Err("no device was ready".to_string());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
