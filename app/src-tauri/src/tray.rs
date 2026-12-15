//! pinohub stays in the tray on a PC: closing the window destroys it (and its WebView), and the
//! connection to the server goes on. The tray's menu makes the window again or quits. Started at login
//! (`--hidden`), only the tray icon appears and no window is made.
//!
//! Without a tray (Linux without libayatana-appindicator), closing the window quits as usual: there
//! would be no way back to a closed window.

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{App, AppHandle, Manager, WebviewWindowBuilder};
use tauri_kit::show_main_window;

const LABEL: &str = "main";

/// The argument of the login item: start without the window.
pub const HIDDEN_ARG: &str = "--hidden";

static TRAY: AtomicBool = AtomicBool::new(false);

pub fn setup(app: &App) {
    // The tray library panics when the system's is missing (Linux): pinohub works on without a tray
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build(app)));
    match built {
        Ok(Ok(())) => TRAY.store(true, Ordering::SeqCst),
        Ok(Err(e)) => eprintln!("pinohub: no tray icon ({e})"),
        Err(_) => eprintln!("pinohub: no tray icon (the system's tray library is missing)"),
    }
}

/// The tray icon. Left click opens the window; the menu has 開く and 終了. Linux (appindicator) does
/// not tell clicks on the icon: a click opens the menu.
fn build(app: &App) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let open = MenuItemBuilder::with_id("tray-open", "開く").build(app)?;
    let quit = MenuItemBuilder::with_id("tray-quit", "終了").build(app)?;
    let menu = MenuBuilder::new(app).items(&[&open, &quit]).build()?;
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("pinohub")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-open" => open_window(app),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Whether the tray icon is there (then the last window closing does not end the app).
pub fn present() -> bool {
    TRAY.load(Ordering::SeqCst)
}

/// The window at start: not made when started at login with a tray (only the icon appears). The first start
/// of a new version is the exception: an update restarts pinohub with the arguments it had (`--hidden`, when it
/// was started at login), and without a window there is no sign that the update finished.
pub fn open_first_window(app: &App) {
    let first_of_version = crate::apps::store::first_start_of_version(env!("CARGO_PKG_VERSION"));
    if present() && std::env::args().any(|a| a == HIDDEN_ARG) && !first_of_version {
        return;
    }
    open_window(app.handle());
}

/// Brings the window to the front. Closing the window destroys it with its WebView (a hidden WebView
/// keeps hundreds of MB while pinohub only keeps the link to the server), so it is made again here.
pub fn open_window(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        show_main_window(app);
        return;
    }
    // Not on the caller's thread: a window made inside an event handler can wait for the very thread it runs on
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(config) = app
            .config()
            .app
            .windows
            .iter()
            .find(|w| w.label == LABEL)
            .cloned()
        else {
            eprintln!("pinohub: no window in the config");
            return;
        };
        match WebviewWindowBuilder::from_config(&app, &config).and_then(|b| b.build()) {
            Ok(w) => {
                let _ = w.set_focus();
            }
            // Two openings at once: the other one made it
            Err(e) => eprintln!("pinohub: the window could not be made ({e})"),
        }
    });
}
