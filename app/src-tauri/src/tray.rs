//! pinohub stays in the tray on a PC: closing the window hides it, and the connection to the server
//! goes on. The tray's menu opens the window again or quits. Started at login (`--hidden`), only the
//! tray icon appears.
//!
//! Without a tray (Linux without libayatana-appindicator), closing the window quits as usual: there
//! would be no way back to a hidden window.

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{App, Manager, Window, WindowEvent};
use tauri_kit::show_main_window;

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
    if TRAY.load(Ordering::SeqCst) && std::env::args().any(|a| a == HIDDEN_ARG) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.hide();
        }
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
            "tray-open" => show_main_window(app),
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
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Closing the window hides it while there is a tray to bring it back.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event {
        if TRAY.load(Ordering::SeqCst) {
            api.prevent_close();
            let _ = window.hide();
        }
    }
}
