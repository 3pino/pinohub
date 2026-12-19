//! The toast that asks, when a device with USB debugging is joined, whether it is to be the extra screen (Windows).
//!
//! It is made with Windows' own toast API and not with the notification plugin, because the plugin cannot take a
//! toast back (the toast has to go when the cable is taken out) and reports a click only while the toast is on the
//! screen. This one stays on the screen until the user answers or it is taken back (`scenario="reminder"`), and a
//! click opens Pinohub's dialog ([`super::request_dialog`]).
//!
//! The toasts are kept on one thread of their own: what is shown is hidden from the same place.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use tauri::AppHandle;
use windows::core::{IInspectable, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier};

const TOAST: &str = r#"<toast scenario="reminder" launch="open"><visual><binding template="ToastGeneric"><text>拡張画面</text><text>拡張画面モードにしますか？</text></binding></visual><actions><action content="開く" arguments="open" activationType="foreground"/><action content="閉じる" arguments="dismiss" activationType="system"/></actions></toast>"#;

/// What Windows calls PowerShell: a build that is not installed has no name of its own, and toasts are shown
/// under another's (what the notification plugin does too).
const POWERSHELL: &str =
    r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";

enum Order {
    Show(AppHandle),
    Hide,
}

static ORDERS: OnceLock<Sender<Order>> = OnceLock::new();

fn send(order: Order) {
    let orders = ORDERS.get_or_init(|| {
        let (send, receive) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("pinohub-toast".into())
            .spawn(move || work(receive));
        send
    });
    let _ = orders.send(order);
}

/// Shows the toast (the one that is shown is taken back first).
pub fn show(app: &AppHandle) {
    send(Order::Show(app.clone()));
}

/// Takes the toast back, from the screen and from the notification center.
pub fn hide() {
    // Nothing was ever shown: there is nothing to take back, and no thread to start for it
    if ORDERS.get().is_some() {
        send(Order::Hide);
    }
}

fn work(receive: Receiver<Order>) {
    // A thread of our own has no Windows Runtime until it asks (an answer that says it has one already is fine)
    // SAFETY: nothing is passed but the kind of apartment
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut shown: Option<(ToastNotifier, ToastNotification)> = None;
    for order in receive {
        if let Some((notifier, toast)) = shown.take() {
            let _ = notifier.Hide(&toast);
        }
        if let Order::Show(app) = order {
            match make(&app) {
                Ok(pair) => shown = Some(pair),
                Err(e) => super::log::line(&format!("the toast cannot be shown: {e}")),
            }
        }
    }
}

fn make(app: &AppHandle) -> windows::core::Result<(ToastNotifier, ToastNotification)> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(TOAST))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    let app_for_click = app.clone();
    let clicked = TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        super::request_dialog(&app_for_click);
        Ok(())
    });
    toast.Activated(&clicked)?;
    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id(app)))?;
    notifier.Show(&toast)?;
    Ok((notifier, toast))
}

/// The installed app is known to Windows by its identifier (its shortcut carries it); a build that runs from its
/// build folder is not.
fn app_id(app: &AppHandle) -> String {
    let from_build_folder = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.display().to_string()))
        .is_some_and(|dir| dir.ends_with(r"\target\debug") || dir.ends_with(r"\target\release"));
    if from_build_folder {
        POWERSHELL.to_string()
    } else {
        app.config().identifier.clone()
    }
}
