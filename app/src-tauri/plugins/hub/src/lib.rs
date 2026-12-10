//! pinohub's resident service on Android (the tailnet node and the local proxy, from neptuel).
//! The commands are not handled in Rust: they go straight to the Kotlin plugin (`android/`).

use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
};

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("hub")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            _api.register_android_plugin("dev.pinohub.hub", "HubPlugin")?;
            Ok(())
        })
        .build()
}
