package dev.pinohub.hub.sync

/** The app's Rust (src-tauri/src/sync/android.rs). Both calls block: never on the main thread. */
internal object SyncNative {
    /** [bridge]: a [SyncBridge], which answers what the Rust asks. */
    external fun start(config: String, bridge: Any)

    /** `{"ok": value}` or `{"error": message}`. */
    external fun call(method: String, args: String): String
}
