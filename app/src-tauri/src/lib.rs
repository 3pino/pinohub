// Installing and updating the 3pino Works apps on a PC (Android does it in the Kotlin plugin).
#[cfg(any(windows, target_os = "linux"))]
mod apps;
// Where a PC keeps its settings and files (~/.3pino-works/pinohub/), and the move there from the old folders.
#[cfg(any(windows, target_os = "linux"))]
mod data;
// A PC's name, the one on the tailnet (Android: the Kotlin plugin's DeviceName.kt).
#[cfg(any(windows, target_os = "linux"))]
mod device_name;
// The link to 3pino Works Server on a PC: messages, notifications and the clips (Android: the Kotlin plugin).
#[cfg(any(windows, target_os = "linux"))]
mod server;
// A clip's content for the screen: its pictures, previews and the text the history came without.
#[cfg(any(windows, target_os = "linux", target_os = "android"))]
mod clip_media;
// A device on USB as an extra screen of this PC (Windows and KDE; the device side is the Kotlin plugin's display/).
#[cfg(any(windows, target_os = "linux"))]
mod display;
// Pinohub Sync: folders of this device kept the same as folders of the server's share (development/sync.md).
#[cfg(any(windows, target_os = "linux", target_os = "android"))]
mod sync;
// Start at login: kept across updates (a PC).
#[cfg(any(windows, target_os = "linux"))]
mod autostart;
// The first-run setup on a PC (whether it is over).
#[cfg(any(windows, target_os = "linux"))]
mod onboarding;
// The tray icon and the window that hides instead of closing (a PC).
#[cfg(any(windows, target_os = "linux"))]
mod tray;
// The tailnet on a PC: the core (sing-box) as a child process, a local proxy (Android: the Kotlin plugin).
#[cfg(any(windows, target_os = "linux"))]
mod tunnel;
// The diagnostic log (設定 → アプリについて → 診断ログ): what Pinohub gives tauri-kit's tauri-plugin-diag.
mod diag;
#[cfg(all(test, windows))]
mod session_end_test;

use tauri_kit::{
    platform::{PlatformInfo, DEFAULT_GLOBAL_NAME},
    BuilderExt,
};

/// Waits while the Windows session ends (sign-out, shutdown): no process is started then. Returns when the sign-out
/// was cancelled, or at once when nothing ends.
#[cfg(any(windows, target_os = "linux"))]
pub(crate) async fn session_goes_on() {
    while tauri_kit::session_end::ending() {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // The extra screen's virtual monitor on KDE is held by this program again, as a process of its own, and nothing
    // else of the app is started in it (display/linux/monitor.rs)
    #[cfg(target_os = "linux")]
    if let Some(code) = display::monitor_process() {
        std::process::exit(code);
    }

    // Before anything keeps a path of the data folder: what Pinohub manages moves into its `app/`
    #[cfg(any(windows, target_os = "linux"))]
    let not_moved = data::move_into_app();
    // Held while this process runs: nothing moves under it
    #[cfg(any(windows, target_os = "linux"))]
    let _in_use = data::hold();

    // Single instance first (desktop only; the shared part is in tauri-kit).
    let builder = tauri::Builder::default();
    // A second launch opens the window (a PC: it is made again when it was closed)
    #[cfg(any(windows, target_os = "linux"))]
    let builder = builder.with_single_instance_then(tray::open_window);
    #[cfg(not(any(windows, target_os = "linux")))]
    let builder = builder.with_single_instance();
    let builder = builder
        // Windows: no process starts once a sign-out or shutdown begins (it would show a dialog that holds it up)
        .with_session_end()
        .with_platform(DEFAULT_GLOBAL_NAME, &PlatformInfo::detect())
        .plugin(tauri_plugin_opener::init())
        // Desktop self-update (updater and process). No-op on Android.
        .with_updater()
        // The diagnostic log: `app.log`, the report, saving, sharing and sending it
        .plugin(tauri_plugin_diag::init(diag::config()))
        // The theme shared by the apps (on a phone, its plugin asks pinohub's own link provider)
        .plugin(tauri_plugin_theme::init("pinohub"));

    // The window opens where and as large as it was last closed (kept while pinohub runs, written at exit)
    #[cfg(any(windows, target_os = "linux"))]
    let window_state = {
        let state = tauri_plugin_window_state::Builder::default();
        match data::window_state_path() {
            Some(path) => state.with_filename(path),
            None => state,
        }
    };
    #[cfg(any(windows, target_os = "linux"))]
    let builder = builder
        .plugin(tauri_plugin_dev::init("pinohub"))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(window_state.build())
        // An update saves, quits and brings back what was there (after the single instance and the window state)
        .plugin(tauri_plugin_update_restart::init("pinohub"))
        // The number of apps with an update on the taskbar and dock icons (Linux; `tray::set_update_badge`)
        .plugin(tauri_kit::launcher_badge::plugin(&tray::DESKTOP_FILES))
        // Started at login: in the tray, without the window
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args([tray::HIDDEN_ARG])
                .build(),
        )
        .setup(move |app| {
            use tauri::Manager;
            use tauri_plugin_diag::DiagExt;
            diag::start_log(app.diag());
            diag::info("app", concat!("Pinohub ", env!("CARGO_PKG_VERSION"), " starts"));
            if let Some(line) = &not_moved {
                diag::warn("data", line);
            }
            // Before anything reads them: the old settings and the tailnet's state are moved, once. This is after
            // the single-instance check, so no other pinohub writes them now.
            let layout = data::init();
            // The tailnet core first: the connection to the server goes through it
            #[cfg(windows)]
            let handle = app.handle().clone();
            let tunnel = tunnel::Tunnel::start(move || {
                #[cfg(windows)]
                tunnel::notify_setup_needed(handle);
            });
            let link = server::ServerLink::start(app.handle(), &tunnel);
            app.manage(tunnel);
            // What is copied on this PC goes to the user's other devices (Pinohub Clip)
            server::clipsync::start(link.clone());
            // The folders which are synchronised (nothing runs while there is none)
            sync::start(app.handle(), &link);
            app.manage(link);
            // A change of settings.jsonc made by hand takes effect at once
            if let Some(layout) = &layout {
                data::watch::start(app.handle(), layout);
            }
            let display = display::Display::new();
            app.manage(display.clone());
            // The question, when a device with USB debugging is joined, whether it is to be the extra screen
            display::start_background(app.handle(), display);
            // Before quitting or restarting for an update: the files being saved are removed, the extra screen ends as
            // when it is stopped, then the core
            {
                use tauri_plugin_update_restart::UpdateRestartExt;
                app.update_restart().on_interrupt(|app| {
                    sync::before_update(app);
                    server::interrupt_saves();
                    if let Some(display) = app.try_state::<display::Display>() {
                        display.stop_now();
                    }
                    if let Some(tunnel) = app.try_state::<tunnel::Tunnel>() {
                        tunnel.stop_now();
                    }
                    Ok(())
                });
            }
            // A restart into a replaced program that no screen asks for waits for the other apps' calls too
            #[cfg(target_os = "linux")]
            apps::watch_own_restart(app.handle().clone());
            tray::setup(app);
            autostart::keep(app.handle());
            tray::open_first_window(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            tauri_kit::commands::open_devtools,
            apps::catalog,
            apps::set_beta,
            apps::install_app,
            apps::install_apps,
            apps::install_status,
            apps::open_catalog_app,
            apps::update_work,
            apps::answer_update_confirm,
            apps::restart_when_clear,
            apps::take_install_results,
            apps::take_install_notices,
            tray::set_update_badge,
            onboarding::pc_onboarded,
            onboarding::set_pc_onboarded,
            tunnel::tunnel_status,
            tunnel::tunnel_options,
            tunnel::set_tunnel_options,
            tunnel::tunnel_setup,
            tunnel::tunnel_stop_os_tailscale,
            data::watch::settings_error,
            display::display_status,
            display::display_start,
            display::display_stop,
            display::display_diagnose,
            display::display_diagnose_stop,
            display::display_options,
            display::display_dialog_requested,
            display::display_pen_permit,
            server::server_status,
            server::set_server,
            server::server_test,
            server::autostart_enabled,
            server::set_autostart,
            server::clips_list,
            server::clips_users,
            server::clip_send_text,
            server::clip_send_file,
            server::clip_send_paths,
            server::clip_copy,
            server::clip_write_image,
            server::clip_preview,
            server::clip_save,
            server::clip_delete,
            clip_media::clip_media,
            clip_media::clip_image,
            clip_media::clip_text,
            sync::pc::sync_status,
            sync::pc::sync_server,
            sync::pc::sync_share_entries,
            sync::pc::sync_default_folder,
            sync::pc::sync_pick_folder,
            sync::pc::sync_check,
            sync::pc::sync_add,
            sync::pc::sync_excludes,
            sync::pc::sync_excluded,
            sync::pc::sync_set_excludes,
            sync::pc::sync_turn,
            sync::pc::sync_check_list,
            sync::pc::sync_parted,
            sync::pc::sync_tree,
            sync::pc::sync_cancel_add,
            sync::pc::sync_open,
            sync::pc::sync_app_settings_check,
            sync::pc::sync_app_settings_start,
            sync::pc::sync_now,
            sync::pc::sync_set_paused,
            sync::pc::sync_set_policy,
            sync::pc::sync_approve,
            sync::pc::sync_revert,
            sync::pc::sync_remove,
            sync::pc::sync_remove_all,
            sync::pc::sync_revert_change,
            sync::pc::sync_problems,
            sync::pc::sync_conflicts,
            sync::pc::sync_conflict,
            sync::pc::sync_resolve,
            sync::pc::sync_files,
            sync::pc::sync_changes,
            sync::pc::sync_change,
            sync::pc::sync_compare,
            sync::pc::sync_versions,
            sync::pc::sync_affected,
            sync::pc::sync_restore,
        ]);
    #[cfg(target_os = "android")]
    let builder = builder.invoke_handler(tauri::generate_handler![
        tauri_kit::commands::open_devtools,
        clip_media::clip_media,
        clip_media::clip_image,
        clip_media::clip_text
    ]);

    #[cfg(target_os = "android")]
    let builder = builder
        .plugin(tauri_plugin_hub::init())
        .plugin(tauri_plugin_apk_updater::init())
        // Saves what the screen shows before an update replaces pinohub, and brings it back
        .plugin(tauri_plugin_update_restart::init("pinohub"));

    let app = builder
        .build(tauri::generate_context!())
        .expect("failed to start pinohub");
    app.run(|_app, _event| {
        // The core is a child process: it ends with pinohub
        #[cfg(any(windows, target_os = "linux"))]
        if let tauri::RunEvent::Exit = &_event {
            use tauri::Manager;
            // Before the core: a running cycle goes through it
            sync::shutdown(_app);
            if let Some(tunnel) = _app.try_state::<tunnel::Tunnel>() {
                tunnel.stop_now();
            }
            // The extra monitor goes with the app
            if let Some(display) = _app.try_state::<display::Display>() {
                display.stop_now();
            }
        }
        // The last window closing does not end pinohub while the tray is there (the window and its
        // WebView are gone, the link to the server stays). The tray's 終了 exits with a code.
        #[cfg(any(windows, target_os = "linux"))]
        if let tauri::RunEvent::ExitRequested {
            api, code: None, ..
        } = &_event
        {
            if tray::present() {
                api.prevent_exit();
            }
        }
    });
}
