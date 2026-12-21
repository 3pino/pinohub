//! Installing and updating the 3pino Works apps on a PC (Linux and Windows). The Android side is the
//! Kotlin plugin (installer/, through Shizuku); the screen calls the same four commands on both:
//! `catalog`, `set_beta`, `install_app`, `open_catalog_app`.
//!
//! The steps of an install: the latest version (`release`) -> the file and its `.sig` from GitHub ->
//! the signature against the key pinned in the catalog (`signature`) -> the OS's way to install
//! (`linux`, `windows`). A file with a wrong signature is never installed.

mod catalog;
#[cfg(target_os = "linux")]
mod linux;
mod parse;
mod release;
mod signature;
pub(crate) mod store;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
use windows as platform;

use catalog::Entry;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::AppHandle;

/// What is installed on this PC.
pub struct Installed {
    pub version: String,
    /// How it was installed (only Linux has to tell: a deb or an AppImage).
    #[cfg_attr(windows, allow(dead_code))]
    pub package: catalog::Package,
}

/// Why an install did not happen. `code` is one the screen has words for (lib/apps.ts `installErrorText`).
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

impl Failure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn install(message: String) -> Self {
        Self::new("install_failed", message)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    id: &'static str,
    name: &'static str,
    pkg: &'static str,
    description: &'static str,
    releases_url: String,
    installed: Option<String>,
    latest: Option<String>,
    latest_error: Option<String>,
    /// There is no launcher icon to read on a PC; the screen draws the app's logo.
    icon: Option<String>,
}

#[derive(Serialize)]
pub struct CatalogReply {
    apps: Vec<App>,
    beta: bool,
}

/// The app's own entry: it updates here too, and what is installed is the version that is running.
const SELF_ID: &str = "pinohub";

async fn describe(entry: &'static Entry, check_latest: bool, beta: bool) -> App {
    // What is installed and which file this PC takes (the release is offered only when that file is there)
    let (found, package) = tauri::async_runtime::spawn_blocking(move || {
        (
            platform::installed(entry).map(|i| i.version),
            platform::package_for(entry),
        )
    })
    .await
    .unwrap_or((None, catalog::Package::Deb));
    let installed = if entry.id == SELF_ID {
        Some(env!("CARGO_PKG_VERSION").to_string())
    } else {
        found
    };
    let (latest, latest_error) = if check_latest {
        match release::latest_tag(entry, beta, package).await {
            Ok(tag) => (tag.map(|t| catalog::version_of(&t).to_string()), None),
            Err(e) => (None, Some(e)),
        }
    } else {
        (None, None)
    };
    App {
        id: entry.id,
        name: entry.name,
        pkg: entry.identifier,
        description: entry.description,
        releases_url: entry.releases_url(),
        installed,
        latest,
        latest_error,
        icon: None,
    }
}

/// The apps, what is installed, and (when asked) the latest versions.
#[tauri::command]
pub async fn catalog(check_latest: bool) -> CatalogReply {
    let beta = store::beta();
    let tasks: Vec<_> = catalog::ENTRIES
        .iter()
        .map(|e| tauri::async_runtime::spawn(describe(e, check_latest, beta)))
        .collect();
    let mut apps = Vec::new();
    for t in tasks {
        if let Ok(app) = t.await {
            apps.push(app);
        }
    }
    CatalogReply { apps, beta }
}

/// Pre-releases count as the latest too.
#[tauri::command]
pub fn set_beta(value: bool) -> Result<(), String> {
    store::set_beta(value)
}

static BUSY: AtomicBool = AtomicBool::new(false);

struct Busy;

impl Busy {
    fn take() -> Option<Self> {
        (!BUSY.swap(true, Ordering::SeqCst)).then_some(Busy)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// A private folder for the files being installed (the file must not change between the check and the install).
fn downloads_dir() -> Result<PathBuf, String> {
    let dir = dirs::cache_dir()
        .ok_or("no cache folder")?
        .join("pinohub")
        .join("downloads");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

async fn run_install(app: AppHandle, id: &str) -> Result<String, Failure> {
    let entry = catalog::by_id(id)
        .ok_or_else(|| Failure::new("unknown_app", format!("unknown app: {id}")))?;
    let _busy = Busy::take().ok_or_else(|| Failure::new("busy", "別のインストールを実行中です"))?;

    let package = tauri::async_runtime::spawn_blocking(move || platform::package_for(entry))
        .await
        .map_err(|e| Failure::install(e.to_string()))?;
    let tag = release::latest_tag(entry, store::beta(), package)
        .await
        .map_err(|e| Failure::new("download_failed", e))?
        .ok_or_else(|| Failure::new("no_release", ""))?;
    let version = catalog::version_of(&tag).to_string();
    let is_self = entry.id == SELF_ID;
    if is_self && !catalog::compare_versions(&version, env!("CARGO_PKG_VERSION")).is_gt() {
        return Err(Failure::new("no_release", ""));
    }
    let name = entry.asset_name(&version, package);

    let dir = downloads_dir().map_err(|e| Failure::new("download_failed", e))?;
    let file = dir.join(&name);
    let url = entry.download_url(&tag, &name);
    release::download(&url, &file)
        .await
        .map_err(|e| Failure::new("download_failed", e))?;
    let sig = release::fetch_text(&format!("{url}.sig"))
        .await
        .map_err(|e| Failure::new("download_failed", format!("署名: {e}")))?;

    let pubkey = entry.pubkey;
    let installed = {
        let file = file.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<(), Failure> {
            let data =
                std::fs::read(&file).map_err(|e| Failure::new("download_failed", e.to_string()))?;
            signature::verify(pubkey, &sig, &data).map_err(|e| Failure::new("bad_signature", e))?;
            drop(data);
            if is_self {
                // The app ends and starts again (what is left of the file is cleared by the next download)
                return platform::install_self(entry, package, &file, &app);
            }
            platform::install(entry, package, &file)
        })
        .await
        .map_err(|e| Failure::install(e.to_string()))?
    };
    if is_self {
        installed?;
        return Ok(version);
    }
    let _ = std::fs::remove_dir_all(&dir);
    installed?;
    Ok(version)
}

/// Downloads the latest version of the app, checks its signature and installs it.
#[tauri::command]
pub async fn install_app(app: AppHandle, id: String) -> Value {
    match run_install(app, &id).await {
        Ok(version) => json!({ "ok": true, "version": version }),
        Err(f) => json!({ "ok": false, "code": f.code, "message": f.message }),
    }
}

/// Starts the app.
#[tauri::command]
pub async fn open_catalog_app(id: String) -> Value {
    let Some(entry) = catalog::by_id(&id) else {
        return json!({ "opened": false });
    };
    let opened = tauri::async_runtime::spawn_blocking(move || platform::launch(entry).is_ok())
        .await
        .unwrap_or(false);
    json!({ "opened": opened })
}

#[cfg(test)]
mod tests {
    /// On this PC, against GitHub: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_catalog_lists_what_is_installed_and_the_latest() {
        let reply = tauri::async_runtime::block_on(super::catalog(true));
        println!("{}", serde_json::to_string_pretty(&reply).unwrap());
        assert_eq!(reply.apps.len(), 5);
        assert!(reply.apps.iter().all(|a| a.latest.is_some()));
    }
}
