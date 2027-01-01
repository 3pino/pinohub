package dev.pinohub.hub.sync

/**
 * Pinohub Sync's engine: the app's Rust (src-tauri/src/sync/android.rs), loaded into the sync's process by
 * [SyncEngine]. Both calls block: never on the main thread.
 */
internal object SyncNative {
    /** [config] as JSON; [bridge] answers what the Rust asks ([SyncBridge]). The folders start. */
    external fun start(config: String, bridge: Any)

    /** `{"ok": value}` or `{"error": message}`. */
    external fun call(method: String, args: String): String
}
