//! The server as a sync folder reaches it. The address and the route are read for each request, so that a change of
//! the server or of the tailnet's proxy needs no restart of the engines. It also keeps what the screen needs and the
//! engine's report does not say: the folder's settings, and whether the server has sync at all.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use pinohub_sync_core::protocol::api::{
    code, ChangeDetail, ChangeList, ChangesQuery, ChangesResponse, CommitRequest, CommitResponse,
    CreateFolder, DeviceReport, JournalQuery, PendingRequest, ResolveRequest, RestoreRequest,
    RevertRequest, RevertResponse, UpdateFolder, VersionList,
};
use pinohub_sync_core::protocol::{
    app_settings, Conflict, Cursor, Entry, FolderInfo, FolderSettings, ShareEntry, ShareSummary,
    Version,
};
use pinohub_sync_core::{HttpRemote, JournalPart, Remote, RemoteError};
use reqwest::blocking::Client;

pub(crate) trait Server: Send + Sync + 'static {
    /// The saved address; empty: none is set.
    fn url(&self) -> String;
    /// A blocking client for the way the server is reached now; `Err`: it cannot be reached yet (why).
    fn client(&self) -> Result<Client, String>;
    /// This device's Pinohub id.
    fn device_id(&self) -> String;
}

/// The HTTP client for the way the server is reached, made again when that changes. A blocking one: made, used and
/// dropped outside an async runtime only.
#[derive(Default)]
pub(crate) struct Clients(Mutex<Option<(Option<String>, Client)>>);

impl Clients {
    /// `proxy`: the URL of the proxy to go through; None: direct.
    pub fn get(&self, proxy: Option<String>) -> Result<Client, String> {
        let mut cached = lock(&self.0);
        if let Some((made_for, client)) = &*cached {
            if *made_for == proxy {
                return Ok(client.clone());
            }
        }
        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            // A connection which died while the device slept is noticed
            .tcp_keepalive(Duration::from_secs(60));
        if let Some(url) = &proxy {
            builder =
                builder.proxy(reqwest::Proxy::all(url).map_err(|e| format!("bad proxy: {e}"))?);
        }
        let client = builder
            .build()
            .map_err(|e| format!("no HTTP client: {e}"))?;
        *cached = Some((proxy, client.clone()));
        Ok(client)
    }
}

/// What was last heard from the server.
#[derive(Default)]
pub(crate) struct Heard {
    pub folder: Option<FolderInfo>,
    /// The server has no sync API: an older version, or sync is not on there.
    pub unsupported: bool,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A server without the sync API answers 404 with no body of its own.
pub(crate) fn is_unsupported(e: &RemoteError) -> bool {
    matches!(e, RemoteError::Api { status: 404, code, .. } if code.is_empty())
}

/// What the screen says when a request fails.
pub(crate) fn error_text(e: &RemoteError) -> String {
    match e {
        RemoteError::Offline(_) => "サーバーに接続できません".into(),
        RemoteError::Unavailable(_) => "サーバーの保存先を使えません".into(),
        RemoteError::FolderNotFound | RemoteError::FolderMissing => {
            "フォルダが見つかりません".into()
        }
        RemoteError::InsufficientStorage => "サーバーの空き容量が不足しています".into(),
        RemoteError::HashMismatch | RemoteError::Stale => {
            "内容が変わりました。もう一度確認してください".into()
        }
        RemoteError::NotFound => "サーバーにありません".into(),
        RemoteError::UpgradeRequired => "Pinohub かサーバーの更新が必要です".into(),
        _ if is_unsupported(e) => "サーバーが未対応です".into(),
        RemoteError::Api { code: c, .. } if c == code::FOLDER_OVERLAP => {
            "他の同期フォルダと重なっています".into()
        }
        RemoteError::Api { code: c, .. } if c == code::NAME_TAKEN => {
            "大文字と小文字のみ違う名前があります".into()
        }
        // The status and the server's words are of how it works inside: they go to the log
        RemoteError::Api { status, code, .. } => {
            crate::diag::warn("sync", &format!("the server answered {status} {code}"));
            "サーバーのエラー".into()
        }
    }
}

/// A cheap handle: one for each folder, so that what it hears is that folder's.
pub(crate) struct LinkRemote {
    server: Arc<dyn Server>,
    /// Of 「アプリの設定」, which has an API of its own.
    app_settings: bool,
    pub heard: Mutex<Heard>,
}

impl LinkRemote {
    pub fn new(server: Arc<dyn Server>) -> Self {
        Self {
            server,
            app_settings: false,
            heard: Mutex::default(),
        }
    }

    pub fn app_settings(server: Arc<dyn Server>) -> Self {
        Self {
            app_settings: true,
            ..Self::new(server)
        }
    }

    fn call<T>(
        &self,
        request: impl FnOnce(&HttpRemote) -> Result<T, RemoteError>,
    ) -> Result<T, RemoteError> {
        let result = self.send(request);
        match &result {
            Ok(_) => lock(&self.heard).unsupported = false,
            Err(e) if is_unsupported(e) => lock(&self.heard).unsupported = true,
            Err(_) => {}
        }
        result
    }

    /// As [`Self::call`], for what an older server does not have: that it is missing says nothing
    /// of whether the server can synchronise.
    fn send<T>(
        &self,
        request: impl FnOnce(&HttpRemote) -> Result<T, RemoteError>,
    ) -> Result<T, RemoteError> {
        let url = self.server.url();
        if url.is_empty() {
            return Err(RemoteError::Offline("no server is set".into()));
        }
        let client = self.server.client().map_err(RemoteError::Offline)?;
        let api = if self.app_settings {
            HttpRemote::app_settings
        } else {
            HttpRemote::new
        };
        request(&api(&url, self.server.device_id(), client))
    }
}

impl Remote for LinkRemote {
    fn folders(&self) -> Result<Vec<FolderInfo>, RemoteError> {
        self.call(|r| r.folders())
    }

    fn removed_folders(&self) -> Result<Vec<String>, RemoteError> {
        self.call(|r| r.removed_folders())
    }

    fn create_folder(&self, request: &CreateFolder) -> Result<FolderInfo, RemoteError> {
        self.call(|r| r.create_folder(request))
    }

    fn update_folder(
        &self,
        folder: &str,
        request: &UpdateFolder,
    ) -> Result<FolderInfo, RemoteError> {
        let info = self.call(|r| r.update_folder(folder, request))?;
        lock(&self.heard).folder = Some(info.clone());
        Ok(info)
    }

    fn delete_folder(&self, folder: &str) -> Result<(), RemoteError> {
        self.call(|r| r.delete_folder(folder))
    }

    fn changes(&self, folder: &str, query: &ChangesQuery) -> Result<ChangesResponse, RemoteError> {
        let response = self.call(|r| r.changes(folder, query))?;
        lock(&self.heard).folder = Some(response.folder.clone());
        Ok(response)
    }

    fn missing_content(&self, folder: &str, hashes: &[String]) -> Result<Vec<String>, RemoteError> {
        self.call(|r| r.missing_content(folder, hashes))
    }

    fn upload(
        &self,
        folder: &str,
        hash: &str,
        size: u64,
        content: Box<dyn Read + Send>,
    ) -> Result<(), RemoteError> {
        self.call(|r| r.upload(folder, hash, size, content))
    }

    fn download(&self, folder: &str, hash: &str, into: &mut dyn Write) -> Result<(), RemoteError> {
        self.call(|r| r.download(folder, hash, into))
    }

    fn journal(&self, folder: &str, query: &JournalQuery) -> Result<JournalPart, RemoteError> {
        self.call(|r| r.journal(folder, query))
    }

    fn append_journal(
        &self,
        folder: &str,
        query: &JournalQuery,
        lines: Vec<u8>,
    ) -> Result<JournalPart, RemoteError> {
        self.call(|r| r.append_journal(folder, query, lines))
    }

    fn commit(&self, folder: &str, request: &CommitRequest) -> Result<CommitResponse, RemoteError> {
        self.call(|r| r.commit(folder, request))
    }

    fn conflicts(&self, folder: &str) -> Result<Vec<Conflict>, RemoteError> {
        self.call(|r| r.conflicts(folder))
    }

    fn resolve(
        &self,
        folder: &str,
        conflict: &str,
        request: &ResolveRequest,
    ) -> Result<(), RemoteError> {
        self.call(|r| r.resolve(folder, conflict, request))
    }

    fn versions(&self, folder: &str, path: &str) -> Result<Vec<Version>, RemoteError> {
        self.call(|r| r.versions(folder, path))
    }

    fn versions_page(
        &self,
        folder: &str,
        path: &str,
        before: Option<&str>,
    ) -> Result<VersionList, RemoteError> {
        self.call(|r| r.versions_page(folder, path, before))
    }

    fn share_summary(&self, path: &str) -> Result<ShareSummary, RemoteError> {
        self.call(|r| r.share_summary(path))
    }

    fn restore(&self, folder: &str, request: &RestoreRequest) -> Result<Entry, RemoteError> {
        self.call(|r| r.restore(folder, request))
    }

    fn pending(&self, folder: &str, request: &PendingRequest) -> Result<(), RemoteError> {
        self.call(|r| r.pending(folder, request))
    }

    fn share_entries(&self, path: &str) -> Result<Vec<ShareEntry>, RemoteError> {
        self.send(|r| r.share_entries(path))
    }

    fn history(&self, folder: &str, before: Option<&str>) -> Result<ChangeList, RemoteError> {
        self.send(|r| r.history(folder, before))
    }

    fn change(
        &self,
        folder: &str,
        change: &str,
        after: Option<&str>,
    ) -> Result<ChangeDetail, RemoteError> {
        self.send(|r| r.change(folder, change, after))
    }

    fn revert_change(
        &self,
        folder: &str,
        change: &str,
        request: &RevertRequest,
    ) -> Result<RevertResponse, RemoteError> {
        self.send(|r| r.revert_change(folder, change, request))
    }

    fn report_device(&self, folder: &str, report: &DeviceReport) -> Result<(), RemoteError> {
        self.send(|r| r.report_device(folder, report))
    }

    fn leave_folder(&self, folder: &str) -> Result<(), RemoteError> {
        self.send(|r| r.leave_folder(folder))
    }

    fn device_id(&self) -> String {
        self.server.device_id()
    }
}

/// A sync folder which is not registered yet, for the counts before it is added: the server's side is empty.
pub(crate) struct NewFolder;

impl Remote for NewFolder {
    fn changes(&self, _: &str, _: &ChangesQuery) -> Result<ChangesResponse, RemoteError> {
        Ok(ChangesResponse {
            folder: FolderInfo {
                id: String::new(),
                path: String::new(),
                settings: FolderSettings::default(),
                status: Default::default(),
                files: 0,
                bytes: 0,
                conflicts: 0,
                devices: Vec::new(),
                conditions: false,
                // no server says yet: what would be sent is counted as if it took every app's
                apps: app_settings::APPS.map(str::to_owned).to_vec(),
            },
            reset: false,
            changes: Vec::new(),
            next: 0,
            more: false,
            head: Cursor {
                seq: 0,
                nonce: String::new(),
            },
        })
    }

    fn folders(&self) -> Result<Vec<FolderInfo>, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn create_folder(&self, _: &CreateFolder) -> Result<FolderInfo, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn update_folder(&self, _: &str, _: &UpdateFolder) -> Result<FolderInfo, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn delete_folder(&self, _: &str) -> Result<(), RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn missing_content(&self, _: &str, _: &[String]) -> Result<Vec<String>, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn upload(&self, _: &str, _: &str, _: u64, _: Box<dyn Read + Send>) -> Result<(), RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn download(&self, _: &str, _: &str, _: &mut dyn Write) -> Result<(), RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn commit(&self, _: &str, _: &CommitRequest) -> Result<CommitResponse, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn journal(&self, _: &str, _: &JournalQuery) -> Result<JournalPart, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn append_journal(
        &self,
        _: &str,
        _: &JournalQuery,
        _: Vec<u8>,
    ) -> Result<JournalPart, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn conflicts(&self, _: &str) -> Result<Vec<Conflict>, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn resolve(&self, _: &str, _: &str, _: &ResolveRequest) -> Result<(), RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn versions(&self, _: &str, _: &str) -> Result<Vec<Version>, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn share_summary(&self, _: &str) -> Result<ShareSummary, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn restore(&self, _: &str, _: &RestoreRequest) -> Result<Entry, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn pending(&self, _: &str, _: &PendingRequest) -> Result<(), RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn share_entries(&self, _: &str) -> Result<Vec<ShareEntry>, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn history(&self, _: &str, _: Option<&str>) -> Result<ChangeList, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn change(&self, _: &str, _: &str, _: Option<&str>) -> Result<ChangeDetail, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn revert_change(
        &self,
        _: &str,
        _: &str,
        _: &RevertRequest,
    ) -> Result<RevertResponse, RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn report_device(&self, _: &str, _: &DeviceReport) -> Result<(), RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn leave_folder(&self, _: &str) -> Result<(), RemoteError> {
        Err(RemoteError::NotFound)
    }
    fn device_id(&self) -> String {
        String::new()
    }
}
