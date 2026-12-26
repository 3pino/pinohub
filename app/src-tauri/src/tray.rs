//! pinohub stays in the tray on a PC: closing the window destroys it (and its WebView), and the
//! connection to the server goes on. The tray's menu makes the window again or quits. Started at login
//! (`--hidden`), only the tray icon appears and no window is made.
//!
//! Without a tray (Linux without libayatana-appindicator), closing the window quits as usual: there
//! would be no way back to a closed window.
//!
//! The 3pino Works apps' updates (the screen counts them, `set_update_badge`) mark the tray icon with a dot and,
//! on Windows, the taskbar button. On Linux, the taskbar and dock icons show the number (tauri-kit's
//! `launcher_badge`; the plugin takes it away when pinohub exits). The count stays here while the window is closed.
//!
//! While Pinohub Sync wants the user (a conflict, a change to confirm, a folder which stopped), the tray icon's dot
//! takes a warning color, also with the window closed.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tauri::{App, AppHandle, Manager, WebviewWindowBuilder};
use tauri_kit::show_main_window;
use tauri_plugin_update_restart::{RestoredWindow, UpdateRestartExt};

const LABEL: &str = "main";

/// The argument of the login item: start without the window.
pub const HIDDEN_ARG: &str = "--hidden";

/// The .desktop files the Linux package installs, both of which can stand for pinohub on the taskbar: Tauri's
/// `pinohub.desktop` (a launcher pinned from the application menu) and `pinohub-app.desktop` (the window, and a
/// launcher pinned from it; `tauri.linux.conf.json`).
pub const DESKTOP_FILES: [&str; 2] = ["pinohub.desktop", "pinohub-app.desktop"];

static TRAY: AtomicBool = AtomicBool::new(false);

/// How many windows have been made: tells the window there is now from an earlier one.
static WINDOWS: AtomicU32 = AtomicU32::new(0);

/// How many 3pino Works apps have an update (the last count the screen sent).
static UPDATES: AtomicU32 = AtomicU32::new(0);

/// How many things of Pinohub Sync want the user.
static SYNC_ATTENTION: AtomicU32 = AtomicU32::new(0);

const TOOLTIP: &str = "Pinohub";
const TOOLTIP_UPDATES: &str = "Pinohub: 更新があります";
const TOOLTIP_SYNC: &str = "Pinohub: 同期の確認が必要です";

/// The screen's count of the apps with an update: the tray icon and the taskbar button show a mark while it is not 0,
/// and Linux's taskbar shows the number.
#[tauri::command]
pub fn set_update_badge(app: AppHandle, count: u32) {
    // Nothing on Windows. Sent every time, unlike the marks below: a taskbar may have lost the number
    tauri_kit::launcher_badge::set(&app, count);
    if UPDATES.swap(count, Ordering::SeqCst) == count {
        return;
    }
    refresh_tray(&app);
    #[cfg(windows)]
    refresh_approval_badge(&app);
}

/// Sent by the sync whenever something of it changed.
pub fn set_sync_attention(app: &AppHandle, count: u64) {
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    if SYNC_ATTENTION.swap(count, Ordering::SeqCst) == count {
        return;
    }
    refresh_tray(app);
    #[cfg(windows)]
    refresh_approval_badge(app);
}

fn refresh_tray(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(tray) = handle.tray_by_id("main") else {
            return;
        };
        let (dot, tooltip) = tray_mark(
            SYNC_ATTENTION.load(Ordering::SeqCst),
            UPDATES.load(Ordering::SeqCst),
        );
        if let Some(icon) = handle.default_window_icon() {
            let icon = match dot {
                Some(color) => with_dot(icon, color),
                None => icon.clone(),
            };
            if let Err(e) = tray.set_icon(Some(icon)) {
                eprintln!("pinohub: cannot update the tray icon: {e}");
            }
        }
        let _ = tray.set_tooltip(Some(tooltip));
    });
}

/// The dot and the words of the tray icon: the sync first, then the apps' updates.
fn tray_mark(sync: u32, updates: u32) -> (Option<[u8; 4]>, &'static str) {
    if sync > 0 {
        (Some(WARNING), TOOLTIP_SYNC)
    } else if updates > 0 {
        (Some(ACCENT), TOOLTIP_UPDATES)
    } else {
        (None, TOOLTIP)
    }
}

/// The accent of Pinohub (design-system's `--accent` at hue 170), the color of the screen's badge.
const ACCENT: [u8; 4] = [0, 118, 102, 255];

/// Amber: what the sync asks the user to look at.
const WARNING: [u8; 4] = [217, 119, 6, 255];

/// The icon with a dot at its upper right, ringed in white.
fn with_dot(icon: &tauri::image::Image<'_>, color: [u8; 4]) -> tauri::image::Image<'static> {
    let (w, h) = (icon.width(), icon.height());
    let mut rgba = icon.rgba().to_vec();
    let size = w.min(h) as f32;
    let radius = size * 0.22;
    let ring = (size * 0.06).max(1.0);
    let (cx, cy) = (w as f32 - radius - ring, radius + ring);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let pixel = if d <= radius {
                color
            } else if d <= radius + ring {
                [255, 255, 255, 255]
            } else {
                continue;
            };
            let i = ((y * w + x) * 4) as usize;
            if let Some(p) = rgba.get_mut(i..i + 4) {
                p.copy_from_slice(&pixel);
            }
        }
    }
    tauri::image::Image::new_owned(rgba, w, h)
}

pub fn setup(app: &App) {
    #[cfg(windows)]
    watch_approval_badge(
        app.handle(),
        app.state::<crate::tunnel::Tunnel>().approval_needed(),
    );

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
        .tooltip(TOOLTIP)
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

#[cfg(windows)]
fn watch_approval_badge(app: &AppHandle, mut approval: tokio::sync::watch::Receiver<bool>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // A minimized window still has a taskbar button, even when its WebView has stopped polling.
        while approval.changed().await.is_ok() {
            refresh_approval_badge(&app);
        }
    });
}

#[cfg(windows)]
fn refresh_approval_badge(app: &AppHandle) {
    let handle = app.clone();
    // Read the current state on the UI thread so window creation and status changes cannot apply stale badges.
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(LABEL) {
            let need = handle.state::<crate::tunnel::Tunnel>().approval_needed();
            // The administrator's approval comes first: without it there is no tailnet
            let icon = if *need.borrow() {
                Some(approval_badge())
            } else if SYNC_ATTENTION.load(Ordering::SeqCst) > 0 {
                Some(dot_badge(WARNING))
            } else if UPDATES.load(Ordering::SeqCst) > 0 {
                Some(dot_badge(ACCENT))
            } else {
                None
            };
            if let Err(e) = window.set_overlay_icon(icon) {
                eprintln!("pinohub: cannot update the taskbar badge: {e}");
            }
        }
    });
}

#[cfg(windows)]
fn approval_badge() -> tauri::image::Image<'static> {
    // Windows draws a 16 px overlay at the lower right of the taskbar icon.
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let dx = 2 * x - 15;
            let dy = 2 * y - 15;
            let radius_sq = dx * dx + dy * dy;
            let mark = (7..=8).contains(&x) && matches!(y, 4..=8 | 10..=11);
            let pixel = match radius_sq {
                0..=169 if !mark => [185, 28, 28, 255],
                0..=240 => [255, 255, 255, 255],
                _ => [0, 0, 0, 0],
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    tauri::image::Image::new_owned(rgba, 16, 16)
}

/// The taskbar's mark for the apps' updates (the accent) or the sync (amber): a dot, ringed in white.
#[cfg(windows)]
fn dot_badge(color: [u8; 4]) -> tauri::image::Image<'static> {
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let dx = 2 * x - 15;
            let dy = 2 * y - 15;
            let pixel = match dx * dx + dy * dy {
                0..=144 => color,
                145..=240 => [255, 255, 255, 255],
                _ => [0, 0, 0, 0],
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    tauri::image::Image::new_owned(rgba, 16, 16)
}

/// Whether the tray icon is there (then the last window closing does not end the app).
pub fn present() -> bool {
    TRAY.load(Ordering::SeqCst)
}

/// The window at start. An update that restarts pinohub brings back what was there: the window, or only the tray icon.
/// Else it is not made when started at login with a tray, except at the first start of a new version: an update by hand
/// or from a version without that restarts pinohub with the arguments it had (`--hidden`, when it was started at
/// login), and without a window there is no sign that the update finished.
pub fn open_first_window(app: &App) {
    let first_of_version = crate::data::store::first_start_of_version(env!("CARGO_PKG_VERSION"));
    let restored = app.update_restart().restored();
    let hidden = std::env::args().any(|a| a == HIDDEN_ARG);
    if window_at_start(restored.as_deref(), present(), hidden, first_of_version) {
        open_window(app.handle());
    }
}

fn window_at_start(
    restored: Option<&[RestoredWindow]>,
    tray: bool,
    hidden: bool,
    first_of_version: bool,
) -> bool {
    // Without a tray there would be no way to a window
    if !tray {
        return true;
    }
    match restored {
        Some(windows) => windows.iter().any(|w| w.label == LABEL && w.visible),
        None => !hidden || first_of_version,
    }
}

/// The window there is now; None while it is closed.
pub fn window_id(app: &AppHandle) -> Option<u32> {
    app.get_webview_window(LABEL)
        .map(|_| WINDOWS.load(Ordering::SeqCst))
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
                WINDOWS.fetch_add(1, Ordering::SeqCst);
                let _ = w.set_focus();
                #[cfg(windows)]
                refresh_approval_badge(&app);
            }
            // Two openings at once: the other one made it
            Err(e) => crate::diag::warn("tray", &format!("the window could not be made ({e})")),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{tray_mark, window_at_start, RestoredWindow, DESKTOP_FILES};

    #[test]
    fn the_tray_marks_the_sync_before_the_updates() {
        assert_eq!(tray_mark(0, 0).0, None);
        assert_eq!(tray_mark(0, 2).1, super::TOOLTIP_UPDATES);
        assert_eq!(tray_mark(1, 2).1, super::TOOLTIP_SYNC);
        assert_ne!(tray_mark(1, 0).0, tray_mark(0, 1).0);
    }

    #[test]
    fn an_update_brings_back_the_window_only_when_there_was_one() {
        let main = |visible| {
            [RestoredWindow {
                label: "main".into(),
                visible,
            }]
        };
        // Restored, whatever the arguments and the version say
        for (hidden, first) in [(false, false), (true, true)] {
            assert!(window_at_start(Some(&main(true)), true, hidden, first));
            assert!(!window_at_start(Some(&main(false)), true, hidden, first));
            assert!(!window_at_start(Some(&[]), true, hidden, first));
        }
        // Without a tray there is a window at any rate
        assert!(window_at_start(Some(&[]), false, true, false));
        // Not after an update: hidden at login, unless the version is new
        assert!(window_at_start(None, true, false, false));
        assert!(!window_at_start(None, true, true, false));
        assert!(window_at_start(None, true, true, true));
    }

    /// The number goes to the .desktop files the .deb installs: Tauri's (named after productName) and the one named
    /// like the window's app_id (the binary's name). A rename of either would silently lose the number.
    #[test]
    fn the_badge_names_the_desktop_files_of_the_deb() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let linux: serde_json::Value = serde_json::from_str(include_str!("../tauri.linux.conf.json")).unwrap();
        let product = format!("{}.desktop", conf["productName"].as_str().unwrap());
        let window = concat!(env!("CARGO_PKG_NAME"), ".desktop");
        assert_eq!(DESKTOP_FILES, [product.as_str(), window]);
        let files = &linux["bundle"]["linux"]["deb"]["files"];
        assert!(files[format!("/usr/share/applications/{window}")].is_string());
    }
}
