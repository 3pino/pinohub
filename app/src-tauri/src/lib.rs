// Installing and updating the 3pino Works apps on a PC (Android does it in the Kotlin plugin).
#[cfg(any(windows, target_os = "linux"))]
mod apps;

use tauri_kit::{
    platform::{PlatformInfo, DEFAULT_GLOBAL_NAME},
    BuilderExt,
};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Single instance first (desktop only; the shared part is in tauri-kit).
    let builder = tauri::Builder::default()
        .with_single_instance()
        .with_platform(DEFAULT_GLOBAL_NAME, &PlatformInfo::detect())
        .plugin(tauri_plugin_opener::init())
        // Desktop self-update (updater and process). No-op on Android.
        .with_updater();

    #[cfg(any(windows, target_os = "linux"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        tauri_kit::commands::open_devtools,
        apps::catalog,
        apps::set_beta,
        apps::install_app,
        apps::open_catalog_app,
    ]);
    #[cfg(not(any(windows, target_os = "linux")))]
    let builder =
        builder.invoke_handler(tauri::generate_handler![tauri_kit::commands::open_devtools]);

    #[cfg(target_os = "android")]
    let builder = builder
        .plugin(tauri_plugin_hub::init())
        .plugin(tauri_plugin_apk_updater::init());

    builder
        .run(tauri::generate_context!())
        .expect("failed to start pinohub");
}
