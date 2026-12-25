//! pinohub's resident service on Android (the tailnet node and the local proxy, from neptuel).
//! The commands are not handled in Rust: they go straight to the Kotlin plugin (`android/`). The app's Rust asks it
//! only for the diagnostic log's parts ([`diag`]).

use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
};

/// The core's part of the diagnostic log (Kotlin `tunnel/DiagReport.kt`). The calls block: not on the main thread.
#[cfg(target_os = "android")]
pub mod diag {
    use serde::{de::DeserializeOwned, Deserialize};
    use tauri::{plugin::PluginHandle, AppHandle, Manager, Runtime};

    pub(crate) struct Handle<R: Runtime>(pub(crate) PluginHandle<R>);

    /// Where the report is sent.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Route {
        /// Empty: no server set.
        pub server_url: String,
        /// The local proxy while the core runs.
        pub proxy_url: Option<String>,
        pub device: String,
    }

    #[derive(Deserialize)]
    pub struct Log {
        pub title: String,
        pub text: String,
    }

    #[derive(Deserialize)]
    struct Text {
        text: String,
    }

    #[derive(Deserialize)]
    struct Logs {
        logs: Vec<Log>,
    }

    #[derive(Deserialize)]
    struct Crash {
        entries: Vec<String>,
    }

    #[derive(Deserialize)]
    struct Done {}

    fn run<T: DeserializeOwned, R: Runtime>(app: &AppHandle<R>, command: &str) -> Result<T, String> {
        let handle = app
            .try_state::<Handle<R>>()
            .ok_or("the hub plugin is not there")?;
        handle
            .0
            .run_mobile_plugin(command, ())
            .map_err(|e| e.to_string())
    }

    pub fn route<R: Runtime>(app: &AppHandle<R>) -> Result<Route, String> {
        run(app, "diagRoute")
    }

    pub fn context<R: Runtime>(app: &AppHandle<R>) -> Result<String, String> {
        run::<Text, R>(app, "diagContext").map(|r| r.text)
    }

    pub fn logs<R: Runtime>(app: &AppHandle<R>) -> Result<Vec<Log>, String> {
        run::<Logs, R>(app, "diagLogs").map(|r| r.logs)
    }

    pub fn crash<R: Runtime>(app: &AppHandle<R>) -> Result<Vec<String>, String> {
        run::<Crash, R>(app, "diagCrash").map(|r| r.entries)
    }

    pub fn clear<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
        run::<Done, R>(app, "diagClear").map(|_| ())
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("hub")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                use tauri::Manager;
                let handle = _api.register_android_plugin("dev.pinohub.hub", "HubPlugin")?;
                _app.manage(diag::Handle(handle));
            }
            Ok(())
        })
        .build()
}
