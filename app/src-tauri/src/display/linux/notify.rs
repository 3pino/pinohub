//! The notification that asks, when a device with USB debugging is joined, whether it is to be the extra screen
//! (Windows' is `toast`). It stays until the user answers or it is taken back (`expire_timeout` 0); a click opens
//! Pinohub's dialog (`super::super::request_dialog`).

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::AppHandle;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// The notification that is shown. The number counts what was asked: one that is shown late is taken back.
struct Shown {
    asked: u64,
    notification: Option<(Connection, u32)>,
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown {
    asked: 0,
    notification: None,
});

fn shown() -> MutexGuard<'static, Shown> {
    SHOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Shows the notification (the one that is shown is taken back first).
pub(crate) fn show(app: &AppHandle) {
    hide();
    let asked = shown().asked;
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("pinohub-notification".into())
        .spawn(move || {
            if let Err(why) = ask(&app, asked) {
                crate::display::log::line(&format!("the notification cannot be shown: {why}"));
            }
        });
}

/// Takes the notification back.
pub(crate) fn hide() {
    let mut shown = shown();
    shown.asked += 1;
    if let Some((bus, id)) = shown.notification.take() {
        close(&bus, id);
    }
}

fn close(bus: &Connection, id: u32) {
    let _ = bus.call_method(
        Some(SERVICE),
        PATH,
        Some(SERVICE),
        "CloseNotification",
        &(id,),
    );
}

/// Shows it and waits for what becomes of it.
fn ask(app: &AppHandle, asked: u64) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let proxy = Proxy::new(&bus, SERVICE, PATH, SERVICE)?;
    // Listened to before it is shown: no answer is missed
    let signals = proxy.receive_all_signals()?;
    // `default` is a click on the notification itself
    let actions = ["default", "開く", "open", "開く", "dismiss", "閉じる"];
    // The app's name and icon
    let hints: HashMap<&str, Value<'_>> =
        HashMap::from([("desktop-entry", Value::from("pinohub-app"))]);
    let id: u32 = proxy.call(
        "Notify",
        &(
            "pinohub",
            0u32,
            "pinohub-app",
            "拡張画面",
            "拡張画面モードにしますか？",
            &actions[..],
            hints,
            0i32,
        ),
    )?;
    {
        let mut shown = shown();
        if shown.asked != asked {
            close(&bus, id);
            return Ok(());
        }
        shown.notification = Some((bus.clone(), id));
    }
    for signal in signals {
        let header = signal.header();
        match header.member().map(|m| m.as_str()) {
            Some("ActionInvoked") => {
                let (which, action): (u32, String) = signal.body().deserialize()?;
                if which == id {
                    if action != "dismiss" {
                        crate::display::request_dialog(app);
                    }
                    close(&bus, id);
                    break;
                }
            }
            Some("NotificationClosed") => {
                let (which, _reason): (u32, u32) = signal.body().deserialize()?;
                if which == id {
                    break;
                }
            }
            _ => {}
        }
    }
    let mut shown = shown();
    if shown.asked == asked {
        shown.notification = None;
    }
    Ok(())
}
