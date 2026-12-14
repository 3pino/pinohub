// The commands live in Kotlin (android/). This only generates the permissions.
const COMMANDS: &[&str] = &[
    "status",
    "get_settings",
    "set_settings",
    "start",
    "stop",
    "restart",
    "test_internet",
    "copy_report",
    "report_progress",
    "run_action",
    "companion_apps",
    "open_app",
    "request_notifications",
    "grant_with_shizuku",
    "shizuku_status",
    "shizuku_request",
    "catalog",
    "install_app",
    "open_catalog_app",
    "open_saved",
    "adguard_read_backup",
    "adguard_save_fixed",
    "install_companion",
    "set_onboarded",
    "set_beta",
    "server_test",
    "pending_setup",
    "find_server",
    "probe_exit",
    "clips_list",
    "clips_users",
    "clip_send_text",
    "clip_send_file",
    "clip_copy",
    "clip_save",
    "clip_delete",
    "pending_share",
    "send_shared",
    "discard_shared",
];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
