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
        .invoke_handler(tauri::generate_handler![tauri_kit::commands::open_devtools])
        .plugin(tauri_plugin_opener::init())
        // Desktop self-update (updater and process). No-op on Android.
        .with_updater();

    #[cfg(target_os = "android")]
    let builder = builder
        .plugin(tauri_plugin_hub::init())
        .plugin(tauri_plugin_apk_updater::init());

    builder
        .run(tauri::generate_context!())
        .expect("failed to start pinohub");
}
