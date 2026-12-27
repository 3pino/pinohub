//! Pinohub Sync on a PC (development/sync.md, 「PC の Pinohub」): folders of this PC kept the same as folders of the
//! server's share. The engine is `pinohub-sync-core`; `host` runs one for each folder and this file joins it to the
//! app: the screen's commands and event, the tray, notifications, the connection to the server and its pushes.

mod detect;
mod host;
mod news;
mod remote;
mod store;
mod tree;
mod view;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pinohub_sync_core::protocol::api::{Choice, RevertMode, RevertResponse};
use pinohub_sync_core::protocol::{path as names, ConflictPolicy, ShareEntry};
use pinohub_sync_core::JoinChoice;
use reqwest::blocking::Client;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_kit::app_paths;

use self::host::{
    Affected, ChangeFiles, ChangePage, Check, Chosen, Compare, ConflictDetail, ConflictSummary,
    ExcludeLists, ListedFile, Options, ServerView, SideRef, SyncHost, Versions,
};
use self::news::Told;
use self::remote::{lock, Server};
use self::tree::{Level, Scope};
use self::view::{ProblemView, SyncView};
use crate::server::ServerLink;
use crate::tunnel::{proxy_url, Route};

/// The event the screen hears when something of the sync changed: it reads `sync_status` again.
pub(crate) const EVENT: &str = "pinohub://sync";
/// What the developer CLI reads (`3pino-works dev pinohub sync`): the view, as the screen has it.
const STATUS_FILE: &str = "status.json";
/// How long after the screen was told that an update is about to replace Pinohub the sync goes on again, when
/// Pinohub did not end.
const UPDATE_GRACE: Duration = Duration::from_secs(90);

/// The server as the sync reaches it: the saved address, through the tailnet core's proxy while that carries the
/// traffic.
struct LinkServer {
    link: ServerLink,
    /// The client made for the proxy port (None: direct).
    client: Mutex<Option<(Option<u16>, Client)>>,
}

impl Server for LinkServer {
    fn url(&self) -> String {
        self.link.status().url
    }

    fn client(&self) -> Result<Client, String> {
        let proxy = match self.link.route() {
            Route::Proxy(port) => Some(port),
            Route::Waiting(why) => return Err(why),
            Route::Direct => None,
        };
        let mut cached = lock(&self.client);
        if let Some((made_for, client)) = &*cached {
            if *made_for == proxy {
                return Ok(client.clone());
            }
        }
        // A blocking client: made, used and dropped outside the async runtime only
        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            // A connection which died while the PC slept is noticed
            .tcp_keepalive(Duration::from_secs(60));
        if let Some(port) = proxy {
            builder = builder.proxy(
                reqwest::Proxy::all(proxy_url(port)).map_err(|e| format!("bad proxy: {e}"))?,
            );
        }
        let client = builder
            .build()
            .map_err(|e| format!("no HTTP client: {e}"))?;
        *cached = Some((proxy, client.clone()));
        Ok(client)
    }

    fn device_id(&self) -> String {
        self.link.device().to_owned()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusFile<'a> {
    version: &'static str,
    updated_ms: u128,
    #[serde(flatten)]
    view: &'a SyncView,
}

pub(crate) struct SyncApp {
    app: AppHandle,
    host: SyncHost,
    dir: PathBuf,
    /// What the user was told, and the view last written for the CLI.
    told: Mutex<(Told, Option<SyncView>)>,
    picked: Picked,
}

/// The folders the picker returned in this run: the screen cannot name another one.
#[derive(Default)]
struct Picked(Mutex<HashSet<String>>);

impl Picked {
    fn keep(&self, root: &str) {
        lock(&self.0).insert(root.to_owned());
    }

    fn check(&self, root: &str) -> Result<(), String> {
        if lock(&self.0).contains(root) {
            Ok(())
        } else {
            Err("フォルダを選択してください".into())
        }
    }
}

/// Folders which are not synchronised, with what is in them and around them: Pinohub's own files, the unified and the
/// old ones (the tailnet's keys are there), and the folder of the works (other apps' secrets).
fn private_dirs(layout: &crate::data::Layout, home: Option<&Path>) -> Vec<PathBuf> {
    let roots = &layout.roots;
    [&roots.config, &roots.cache, &roots.local_data]
        .into_iter()
        .cloned()
        .chain(roots.unified.clone())
        .chain(home.map(|home| home.join(app_paths::ROOT_DIR_NAME)))
        .chain(std::env::var_os(app_paths::HOME_ENV).map(PathBuf::from))
        .collect()
}

impl SyncApp {
    /// Something the view shows may have changed. Called from the engines' threads.
    fn changed(&self) {
        let mut told = lock(&self.told);
        let view = self.host.view();
        let _ = self.app.emit(EVENT, ());
        crate::tray::set_sync_attention(&self.app, view.attention);
        for body in told.0.news(&view) {
            self.notify(body);
        }
        for (folder, change) in self.host.take_large() {
            self.notify(news::large_text(&folder, &change));
        }
        for folder in self.host.take_removed() {
            self.notify(format!("{folder}: 全デバイスで解除されました"));
        }
        // Nothing is written for a PC which has never had a sync folder
        let nothing_yet = view.folders.is_empty() && told.1.is_none();
        if !nothing_yet && told.1.as_ref() != Some(&view) {
            self.write_status(&view);
            told.1 = Some(view);
        }
    }

    fn notify(&self, body: String) {
        let app = self.app.clone();
        // The OS's notification service can be slow to answer: not on the engine's thread
        tauri::async_runtime::spawn_blocking(move || {
            use tauri_plugin_notification::NotificationExt;
            if let Err(e) = app
                .notification()
                .builder()
                .title("Pinohub Sync")
                .body(body)
                .show()
            {
                crate::diag::warn("sync", &format!("cannot show the notification: {e}"));
            }
        });
    }

    fn write_status(&self, view: &SyncView) {
        let file = StatusFile {
            version: env!("CARGO_PKG_VERSION"),
            updated_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis()),
            view,
        };
        let written = serde_json::to_vec_pretty(&file)
            .map_err(std::io::Error::from)
            .and_then(|bytes| app_paths::fs::atomic_write(&self.dir.join(STATUS_FILE), &bytes));
        if let Err(e) = written {
            crate::diag::warn_change("sync", &format!("cannot write the status: {}", e.kind()));
        }
    }
}

/// Starts the folders (a sync at start). Nothing runs while there is none.
pub(crate) fn start(app: &AppHandle, link: &ServerLink) {
    let Some(layout) = crate::data::layout() else {
        crate::diag::warn("sync", "no data folder: the sync does not run");
        return;
    };
    let dir = layout.sync_dir();
    let home = dirs::home_dir();
    let private = private_dirs(&layout, home.as_deref());
    let handle = app.clone();
    let host = SyncHost::start(Options {
        dir: dir.clone(),
        server: Arc::new(LinkServer {
            link: link.clone(),
            client: Mutex::new(None),
        }),
        device: crate::server::device_name(),
        home,
        private,
        triggers: host::TRIGGERS,
        quiet: Duration::from_secs(3),
        changed: Arc::new(move || {
            if let Some(sync) = handle.try_state::<SyncApp>() {
                sync.changed();
            }
        }),
    });
    app.manage(SyncApp {
        app: app.clone(),
        host: host.clone(),
        dir,
        told: Mutex::default(),
        picked: Picked::default(),
    });
    follow(app.clone(), link.clone(), host);
}

/// A cycle once the server is reached again (also after the PC slept), or at once for another address.
fn follow(app: AppHandle, link: ServerLink, host: SyncHost) {
    let mut changes = link.changes();
    tauri::async_runtime::spawn(async move {
        let mut last = (String::new(), "off");
        loop {
            let status = link.status();
            let now = (status.url, status.state);
            let ask = now != last && (now.1 == "connected" || now.0 != last.0);
            last = now;
            let (app, host) = (app.clone(), host.clone());
            tauri::async_runtime::spawn_blocking(move || {
                if ask {
                    host.sync_now(None);
                }
                if let Some(sync) = app.try_state::<SyncApp>() {
                    sync.changed();
                }
            });
            if changes.changed().await.is_err() {
                return;
            }
        }
    });
}

/// A push of the server: a folder changed.
pub(crate) fn pushed(app: &AppHandle, data: &serde_json::Value) {
    let Some(folder) = data.get("folder").and_then(|v| v.as_str()) else {
        return;
    };
    if let Some(sync) = app.try_state::<SyncApp>() {
        let (host, folder) = (sync.host.clone(), folder.to_owned());
        tauri::async_runtime::spawn_blocking(move || host.sync_now(Some(&folder)));
    }
}

/// Before Pinohub ends.
pub(crate) fn shutdown(app: &AppHandle) {
    if let Some(sync) = app.try_state::<SyncApp>() {
        sync.host.shutdown();
    }
}

/// Before an update replaces Pinohub; it goes on when the update did not end it.
pub(crate) fn before_update(app: &AppHandle) {
    let Some(sync) = app.try_state::<SyncApp>() else {
        return;
    };
    sync.host.quiesce(Duration::from_secs(5));
    let host = sync.host.clone();
    std::thread::spawn(move || {
        std::thread::sleep(UPDATE_GRACE);
        host.resume();
    });
}

/// The diagnostic report's section: states and counts.
pub(crate) fn diagnose(app: &AppHandle) -> String {
    app.try_state::<SyncApp>()
        .map_or_else(|| "not started\n".into(), |sync| sync.host.diagnose())
}

/// Runs a call of the host, which may block, away from the async runtime.
async fn blocking<T: Send + 'static>(
    sync: State<'_, SyncApp>,
    call: impl FnOnce(&SyncHost) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let host = sync.host.clone();
    tauri::async_runtime::spawn_blocking(move || call(&host))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn sync_status(sync: State<'_, SyncApp>) -> Result<SyncView, String> {
    blocking(sync, |host| Ok(host.view())).await
}

#[tauri::command]
pub async fn sync_server(sync: State<'_, SyncApp>) -> Result<ServerView, String> {
    blocking(sync, |host| Ok(host.server())).await
}

#[tauri::command]
pub async fn sync_share_entries(
    sync: State<'_, SyncApp>,
    path: String,
) -> Result<Vec<ShareEntry>, String> {
    blocking(sync, move |host| host.share_entries(&path)).await
}

/// A folder of this device: as it is given back to the commands, and as it is shown.
#[derive(Serialize)]
pub(crate) struct Place {
    root: String,
    shown: String,
}

fn place(sync: &SyncApp, root: String) -> Place {
    sync.picked.keep(&root);
    Place {
        shown: view::shown_root(Path::new(&root), dirs::home_dir().as_deref()),
        root,
    }
}

/// Where a sync folder is downloaded to unless another place is picked: in the documents.
#[tauri::command]
pub async fn sync_default_folder(
    sync: State<'_, SyncApp>,
    name: String,
) -> Result<Option<Place>, String> {
    if names::check_name(&name).is_err() {
        return Ok(None);
    }
    Ok(dirs::document_dir().map(|dir| place(&sync, dir.join(name).display().to_string())))
}

/// The folder picker; None when it was cancelled.
#[tauri::command]
pub async fn sync_pick_folder(
    app: AppHandle,
    sync: State<'_, SyncApp>,
) -> Result<Option<Place>, String> {
    use tauri_plugin_dialog::DialogExt;
    let (picked, wait) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("同期するフォルダ")
        .pick_folder(move |folder| {
            let _ = picked.send(folder);
        });
    let picked = wait
        .await
        .ok()
        .flatten()
        .and_then(|folder| folder.into_path().ok())
        .map(|path| path.display().to_string());
    Ok(picked.map(|root| place(&sync, root)))
}

#[tauri::command]
pub async fn sync_check(
    sync: State<'_, SyncApp>,
    root: String,
    path: String,
    all: Option<Vec<String>>,
    here: Vec<String>,
) -> Result<Check, String> {
    sync.picked.check(&root)?;
    let chosen = Chosen { all, here };
    blocking(sync, move |host| host.check_with(&root, &path, &chosen)).await
}

#[tauri::command]
pub async fn sync_add(
    sync: State<'_, SyncApp>,
    root: String,
    path: String,
    if_empty: bool,
    choice: Option<JoinChoice>,
    all: Option<Vec<String>>,
    here: Vec<String>,
) -> Result<bool, String> {
    sync.picked.check(&root)?;
    let chosen = Chosen { all, here };
    blocking(sync, move |host| {
        host.add_with(&root, &path, if_empty, choice, chosen)
    })
    .await
}

#[tauri::command]
pub async fn sync_excludes(
    sync: State<'_, SyncApp>,
    id: Option<String>,
) -> Result<ExcludeLists, String> {
    blocking(sync, move |host| host.excludes(id.as_deref())).await
}

#[tauri::command]
pub async fn sync_excluded(sync: State<'_, SyncApp>, id: String) -> Result<u64, String> {
    blocking(sync, move |host| host.excluded(&id)).await
}

#[tauri::command]
pub async fn sync_set_excludes(
    sync: State<'_, SyncApp>,
    id: String,
    all: Option<Vec<String>>,
    here: Option<Vec<String>>,
) -> Result<(), String> {
    blocking(sync, move |host| host.set_excludes(&id, all, here)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn sync_tree(
    sync: State<'_, SyncApp>,
    id: Option<String>,
    root: Option<String>,
    all: Vec<String>,
    here: Vec<String>,
    scope: Scope,
    open: Vec<String>,
    fresh: bool,
) -> Result<Vec<Level>, String> {
    if let Some(root) = &root {
        sync.picked.check(root)?;
    }
    blocking(sync, move |host| {
        host.tree(
            id.as_deref(),
            root.as_deref(),
            &all,
            &here,
            scope,
            &open,
            fresh,
        )
    })
    .await
}

#[tauri::command]
pub async fn sync_cancel_add(sync: State<'_, SyncApp>) -> Result<(), String> {
    blocking(sync, |host| {
        host.cancel_add();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn sync_open(app: AppHandle, sync: State<'_, SyncApp>, id: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let root = blocking(sync, move |host| host.root_of(&id)).await?;
    app.opener()
        .open_path(root.display().to_string(), None::<&str>)
        .map_err(|_| {
            // The system's message can hold the folder's path: not logged
            crate::diag::warn("sync", "a folder cannot be opened by the system");
            "フォルダを開けません".to_owned()
        })
}

#[tauri::command]
pub async fn sync_now(sync: State<'_, SyncApp>, id: Option<String>) -> Result<(), String> {
    blocking(sync, move |host| {
        host.sync_now(id.as_deref());
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn sync_set_paused(
    sync: State<'_, SyncApp>,
    id: String,
    paused: bool,
) -> Result<(), String> {
    blocking(sync, move |host| host.set_paused(&id, paused)).await
}

#[tauri::command]
pub async fn sync_set_policy(
    sync: State<'_, SyncApp>,
    id: String,
    policy: ConflictPolicy,
) -> Result<(), String> {
    blocking(sync, move |host| host.set_policy(&id, policy)).await
}

#[tauri::command]
pub async fn sync_approve(
    sync: State<'_, SyncApp>,
    id: String,
    token: String,
) -> Result<(), String> {
    blocking(sync, move |host| host.approve(&id, &token)).await
}

#[tauri::command]
pub async fn sync_revert(
    sync: State<'_, SyncApp>,
    id: String,
    token: String,
) -> Result<bool, String> {
    blocking(sync, move |host| host.revert(&id, &token)).await
}

#[tauri::command]
pub async fn sync_remove(sync: State<'_, SyncApp>, id: String) -> Result<(), String> {
    blocking(sync, move |host| host.remove(&id).map(drop)).await
}

#[tauri::command]
pub async fn sync_remove_all(sync: State<'_, SyncApp>, id: String) -> Result<(), String> {
    blocking(sync, move |host| host.remove_all(&id)).await
}

#[tauri::command]
pub async fn sync_close_large(
    sync: State<'_, SyncApp>,
    id: String,
    change: String,
) -> Result<(), String> {
    blocking(sync, move |host| host.close_large(&id, &change)).await
}

#[tauri::command]
pub async fn sync_revert_change(
    sync: State<'_, SyncApp>,
    id: String,
    change: String,
    mode: RevertMode,
    path: Option<String>,
    preview: bool,
) -> Result<RevertResponse, String> {
    blocking(sync, move |host| {
        host.revert_change(&id, &change, mode, path, preview)
    })
    .await
}

#[tauri::command]
pub async fn sync_problems(
    sync: State<'_, SyncApp>,
    id: String,
) -> Result<Vec<ProblemView>, String> {
    blocking(sync, move |host| host.problems(&id)).await
}

#[tauri::command]
pub async fn sync_conflicts(
    sync: State<'_, SyncApp>,
    id: String,
) -> Result<Vec<ConflictSummary>, String> {
    blocking(sync, move |host| host.conflicts(&id)).await
}

#[tauri::command]
pub async fn sync_conflict(
    sync: State<'_, SyncApp>,
    id: String,
    conflict: String,
) -> Result<ConflictDetail, String> {
    blocking(sync, move |host| host.conflict(&id, &conflict)).await
}

#[tauri::command]
pub async fn sync_resolve(
    sync: State<'_, SyncApp>,
    id: String,
    conflict: String,
    choice: Choice,
    current_version: Option<String>,
) -> Result<(), String> {
    blocking(sync, move |host| {
        host.resolve(&id, &conflict, choice, current_version)
    })
    .await
}

#[tauri::command]
pub async fn sync_files(sync: State<'_, SyncApp>, id: String) -> Result<Vec<ListedFile>, String> {
    blocking(sync, move |host| host.listed_files(&id)).await
}

#[tauri::command]
pub async fn sync_changes(
    sync: State<'_, SyncApp>,
    id: String,
    before: Option<String>,
) -> Result<ChangePage, String> {
    blocking(sync, move |host| host.changes(&id, before.as_deref())).await
}

#[tauri::command]
pub async fn sync_change(
    sync: State<'_, SyncApp>,
    id: String,
    change: String,
    after: Option<String>,
) -> Result<ChangeFiles, String> {
    blocking(sync, move |host| {
        host.change(&id, &change, after.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn sync_compare(
    sync: State<'_, SyncApp>,
    id: String,
    path: String,
    before: Option<SideRef>,
    after: Option<SideRef>,
) -> Result<Compare, String> {
    blocking(sync, move |host| host.compare(&id, &path, before, after)).await
}

#[tauri::command]
pub async fn sync_versions(
    sync: State<'_, SyncApp>,
    id: String,
    path: String,
    before: Option<String>,
) -> Result<Versions, String> {
    blocking(sync, move |host| {
        host.versions(&id, &path, before.as_deref())
    })
    .await
}

/// The files of the large change which waits.
#[tauri::command]
pub async fn sync_affected(
    sync: State<'_, SyncApp>,
    id: String,
    token: String,
) -> Result<Vec<Affected>, String> {
    blocking(sync, move |host| host.affected(&id, &token)).await
}

#[tauri::command]
pub async fn sync_restore(
    sync: State<'_, SyncApp>,
    id: String,
    path: String,
    version: String,
    current_version: Option<String>,
) -> Result<(), String> {
    blocking(sync, move |host| {
        host.restore(&id, &path, &version, current_version)
    })
    .await
}
