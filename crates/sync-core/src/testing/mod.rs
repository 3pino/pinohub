//! The scenarios run here against [`HttpMemoryServer`]; the real server runs the same ones by
//! implementing [`TestServer`] and using [`crate::sync_scenarios!`].

mod http_server;
mod memory;
mod permissions;
mod random;
pub mod scenarios;

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use pinohub_sync_protocol::api::{
    ChangeDetail, ChangeList, ChangesQuery, ChangesResponse, CommitRequest, CommitResponse,
    CreateFolder, DeviceReport, JournalQuery, Op, OpResult, PendingRequest, ResolveRequest,
    RestoreRequest, RevertRequest, RevertResponse, UpdateFolder, VersionList,
};
use pinohub_sync_protocol::exclude::{Excludes, Platform};
use pinohub_sync_protocol::path::{self as names, MARKER_DIR};
use pinohub_sync_protocol::{
    hash, Conflict, Entry, EntryKind, Failure, FolderInfo, FolderSettings, ShareEntry,
    ShareSummary, Version,
};

pub use http_server::HttpMemoryServer;

/// Until dropped, the engines of this thread tell files apart only by what Windows tells of them.
pub fn as_on_windows() -> impl Drop {
    crate::fsutil::as_windows::begin()
}

/// Until dropped, the storage of this thread's engines keeps no permissions: as FAT, it shows 755
/// for every file, whatever is set.
pub fn on_a_storage_without_permissions() -> impl Drop {
    use crate::fsutil::storage;
    storage::begin(storage::Kind::Fixed)
}

/// Until dropped, the group and the others never get to write on the storage of this thread's
/// engines, while what is tried there otherwise stays.
pub fn on_a_storage_without_shared_write() -> impl Drop {
    use crate::fsutil::storage;
    storage::begin(storage::Kind::NoSharedWrite)
}

use crate::remote::{JournalPart, Remote, RemoteResult};
use crate::{Apps, Engine, EngineConfig, Gate, HttpRemote, Status, Step, SyncReport};

pub trait TestServer: Send + Sync {
    fn remote(&self, device: &str) -> Arc<dyn Remote>;
    /// The address of its HTTP API, for a scenario which needs another process.
    fn url(&self) -> String;
    /// Writes a file into the share itself, as over SMB, and has the server notice it.
    fn share_write(&self, folder: &str, path: &str, content: &[u8]);
    fn share_delete(&self, folder: &str, path: &str);
    /// Writes a file into the share itself which the server does not notice yet.
    fn share_write_unnoticed(&self, folder: &str, path: &str, content: &[u8]);
    /// Removes a file or a folder of the share which the server does not notice yet.
    fn share_delete_unnoticed(&self, folder: &str, path: &str);
    /// Has the server read what was written to the share. One which empties the folder waits
    /// for a person.
    fn share_notice(&self, folder: &str);
    /// Makes the folder's history older, as if so long had passed.
    fn age_history(&self, folder: &str, by_ms: i64);
    /// A copy of the database, to put back with [`TestServer::restore`].
    fn snapshot(&self) -> Box<dyn Any>;
    fn restore(&self, snapshot: Box<dyn Any>);
    fn set_storage(&self, available: bool);
}

pub struct Rig {
    pub server: Arc<dyn TestServer>,
    pub folder: String,
    dir: tempfile::TempDir,
}

impl Rig {
    pub fn new(server: Arc<dyn TestServer>) -> Self {
        Self::with(server, FolderSettings::default())
    }

    pub fn with(server: Arc<dyn TestServer>, settings: FolderSettings) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let request = CreateFolder {
            path: format!("sync-test-{}-{number}", std::process::id()),
            settings,
        };
        let folder = server
            .remote("setup")
            .create_folder(&request)
            .expect("create the sync folder");
        Self {
            server,
            folder: folder.id,
            dir: tempfile::tempdir().expect("temporary folder"),
        }
    }

    pub fn scratch(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::create_dir_all(&path).expect("scratch folder");
        path
    }

    pub fn device(&self, name: &str) -> Device {
        self.add_device(name, false)
    }

    pub fn app_settings_device(&self, name: &str) -> Device {
        self.add_device(name, true)
    }

    fn add_device(&self, name: &str, app_settings: bool) -> Device {
        let root = self.scratch(name);
        let mut device = Device {
            name: name.to_owned(),
            root,
            state_db: self.dir.path().join(format!("{name}.db")),
            folder: self.folder.clone(),
            remote: self.server.remote(name),
            quiet: Duration::ZERO,
            reserve_bytes: 0,
            permissions: true,
            ignore_here: Vec::new(),
            gate: Gate::default(),
            removable: false,
            media_store: false,
            app_settings,
            apps: Apps::default(),
            platform: Platform::Linux,
            tailnet_name: Some(name.to_owned()),
            engine: None,
        };
        let engine = Engine::add(device.config(), device.remote.clone()).expect("add the folder");
        device.engine = Some(engine);
        device
    }

    pub fn remote(&self) -> Arc<dyn Remote> {
        self.server.remote("observer")
    }

    /// Every entry of the sync folder, with the deletion records.
    pub fn entries(&self) -> BTreeMap<String, Entry> {
        entries_of(self.remote().as_ref(), &self.folder)
    }

    pub fn share(&self) -> BTreeMap<String, String> {
        let remote = self.remote();
        self.entries()
            .into_iter()
            .filter(|(_, e)| e.kind == EntryKind::File)
            .map(|(path, e)| {
                let content = e.content.expect("content");
                let mut bytes = Vec::new();
                remote
                    .download(&self.folder, &content.hash, &mut bytes)
                    .expect("download");
                (path, String::from_utf8_lossy(&bytes).into_owned())
            })
            .collect()
    }

    pub fn conflicts(&self) -> Vec<Conflict> {
        self.remote().conflicts(&self.folder).expect("conflicts")
    }

    pub fn server_has(&self, content: &str) -> bool {
        contents_of(self.remote().as_ref(), &self.folder)
            .contains(&hash::hash_bytes(content.as_bytes()))
    }
}

fn entries_of(remote: &dyn Remote, folder: &str) -> BTreeMap<String, Entry> {
    let mut entries = BTreeMap::new();
    let mut since = 0;
    loop {
        let query = ChangesQuery {
            since,
            ..ChangesQuery::default()
        };
        let response = remote.changes(folder, &query).expect("changes");
        for entry in response.changes {
            entries.insert(entry.path.clone(), entry);
        }
        if !response.more {
            return entries;
        }
        since = response.next;
    }
}

fn contents_of(remote: &dyn Remote, folder: &str) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for path in entries_of(remote, folder).keys() {
        let versions = remote.versions(folder, path).expect("versions");
        all.extend(
            versions
                .into_iter()
                .filter_map(|v| v.content.map(|c| c.hash)),
        );
    }
    let conflicts = remote.conflicts(folder).expect("conflicts");
    all.extend(conflicts.into_iter().map(|c| c.content.hash));
    all
}

pub struct Device {
    pub name: String,
    pub root: PathBuf,
    pub state_db: PathBuf,
    pub folder: String,
    pub remote: Arc<dyn Remote>,
    pub quiet: Duration,
    pub reserve_bytes: u64,
    pub permissions: bool,
    pub ignore_here: Vec<String>,
    pub gate: Gate,
    pub removable: bool,
    pub media_store: bool,
    pub app_settings: bool,
    pub apps: Apps,
    pub platform: Platform,
    pub tailnet_name: Option<String>,
    engine: Option<Engine>,
}

pub fn tree(root: &Path) -> (BTreeMap<String, String>, BTreeSet<String>) {
    fn walk(
        dir: &Path,
        rel: Option<&str>,
        excludes: &Excludes,
        files: &mut BTreeMap<String, String>,
        dirs: &mut BTreeSet<String>,
    ) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = names::join(rel, &name);
            let kind = entry.file_type().expect("file type");
            if name == MARKER_DIR || excludes.is_excluded(&path, kind.is_dir()) {
                continue;
            }
            if kind.is_dir() {
                dirs.insert(path.clone());
                walk(&entry.path(), Some(&path), excludes, files, dirs);
            } else if kind.is_file() {
                let bytes = fs::read(entry.path()).expect("read");
                files.insert(path, String::from_utf8_lossy(&bytes).into_owned());
            }
        }
    }
    let excludes = Excludes::of(&FolderSettings::default()).expect("default excludes");
    let (mut files, mut dirs) = (BTreeMap::new(), BTreeSet::new());
    walk(root, None, &excludes, &mut files, &mut dirs);
    (files, dirs)
}

impl Device {
    pub fn config(&self) -> EngineConfig {
        let mut config = EngineConfig::new(&self.folder, &self.root, &self.state_db, &self.name);
        config.quiet = self.quiet;
        config.reserve_bytes = self.reserve_bytes;
        config.permissions = self.permissions;
        config.ignore_here = self.ignore_here.clone();
        config.gate = self.gate.clone();
        config.removable = self.removable;
        config.media_store = self.media_store;
        config.app_settings = self.app_settings;
        config.apps = self.apps.clone();
        config.platform = self.platform;
        config.tailnet_name.clone_from(&self.tailnet_name);
        config
    }

    pub fn on_a_phone(&mut self, ready: &Arc<Mutex<Vec<&'static str>>>) {
        let ready = ready.clone();
        self.apps = Apps::phone(move || {
            let ready = ready.lock().expect("apps");
            ready.iter().map(|app| (*app).to_owned()).collect()
        });
        self.platform = Platform::Android;
        self.permissions = false;
        self.media_store = true;
        self.reopen();
    }

    /// What the conditions of a folder's list see of this device from now on.
    pub fn becomes(&mut self, platform: Platform, name: Option<&str>) {
        self.platform = platform;
        self.tailnet_name = name.map(str::to_owned);
        self.reopen();
    }

    pub fn leave_out(&mut self, lines: &[&str]) {
        let lines: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        self.ignore_here.clone_from(&lines);
        self.engine().set_ignore_here(lines).expect("exclude here");
    }

    pub fn engine(&mut self) -> &mut Engine {
        self.engine.as_mut().expect("engine")
    }

    pub fn take_engine(&mut self) -> Engine {
        self.engine.take().expect("engine")
    }

    /// Opens the engine again, as after a restart of the process.
    pub fn reopen(&mut self) {
        self.engine = None;
        self.engine = Some(Engine::open(self.config(), self.remote.clone()).expect("open"));
    }

    /// As the records of an app of before permissions were recorded.
    pub fn forget_modes(&self) {
        let db = rusqlite::Connection::open(&self.state_db).expect("the state database");
        db.execute("UPDATE base SET entry = json_remove(entry, '$.mode')", [])
            .expect("records");
    }

    /// As when the state database is lost.
    pub fn lose_state(&mut self) {
        self.engine = None;
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.state_db.clone().into_os_string();
            name.push(suffix);
            let _ = fs::remove_file(name);
        }
        self.reopen();
    }

    pub fn observe(&mut self, observer: impl Fn(Step<'_>) + Send + Sync + 'static) {
        self.engine().set_observer(Arc::new(observer));
    }

    pub fn sync(&mut self) -> SyncReport {
        self.engine().sync_once().expect("sync")
    }

    pub fn sync_ok(&mut self) -> SyncReport {
        let report = self.sync();
        assert_eq!(
            report.status,
            Status::UpToDate,
            "{}: {:?}",
            self.name,
            report.problems
        );
        report
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        let mut path = self.root.clone();
        path.extend(rel.split('/'));
        path
    }

    pub fn write(&self, rel: &str, content: &str) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("parents");
        fs::write(path, content).expect("write");
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.path(rel)).ok()
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).exists()
    }

    pub fn remove(&self, rel: &str) {
        let path = self.path(rel);
        if path.is_dir() {
            fs::remove_dir_all(path).expect("remove the folder");
        } else {
            fs::remove_file(path).expect("remove the file");
        }
    }

    pub fn rename(&self, from: &str, to: &str) {
        let to = self.path(to);
        fs::create_dir_all(to.parent().expect("parent")).expect("parents");
        fs::rename(self.path(from), to).expect("rename");
    }

    pub fn mkdir(&self, rel: &str) {
        fs::create_dir_all(self.path(rel)).expect("mkdir");
    }

    pub fn set_modified(&self, rel: &str, time: SystemTime) {
        let file = fs::File::options()
            .write(true)
            .open(self.path(rel))
            .expect("open");
        file.set_times(fs::FileTimes::new().set_modified(time))
            .expect("set the time");
    }

    pub fn files(&self) -> BTreeMap<String, String> {
        tree(&self.root).0
    }

    pub fn dirs(&self) -> BTreeSet<String> {
        tree(&self.root).1
    }
}

/// Synchronises the devices in turn, confirming large changes, until nothing changes any more.
/// Then every device must have the same files and folders as the share.
pub fn converge(rig: &Rig, devices: &mut [&mut Device]) {
    let mut last = Vec::new();
    for _ in 0..20 {
        let mut still = true;
        last.clear();
        for device in devices.iter_mut() {
            let report = device.sync();
            if let Status::NeedsConfirm(change) = &report.status {
                device.engine().approve(&change.token).expect("approve");
            }
            still &= report.status == Status::UpToDate && !report.changed();
            last.push((device.name.clone(), report));
        }
        if still {
            let share = rig.share();
            let folders: BTreeSet<String> = rig
                .entries()
                .into_iter()
                .filter(|(_, e)| e.kind == EntryKind::Dir)
                .map(|(path, _)| path)
                .collect();
            for device in devices.iter() {
                let (files, dirs) = tree(&device.root);
                assert_eq!(files, share, "files of {}: {last:#?}", device.name);
                assert_eq!(dirs, folders, "folders of {}", device.name);
            }
            return;
        }
    }
    panic!("the devices do not settle: {last:#?}");
}

pub struct Wrapped {
    pub inner: Arc<dyn Remote>,
    pub uploads: AtomicUsize,
    pub downloads: AtomicUsize,
    /// Each download breaks off after half of the content.
    pub break_downloads: bool,
    /// So many commits reach the server; the connection is broken at the next ones.
    pub commits: AtomicUsize,
    /// The server applies commits, and its answers are lost.
    pub lose_answers: bool,
    /// Added to every page of changes.
    pub extra_entries: Vec<Entry>,
    /// The server cannot apply what is sent for these paths.
    pub failing: Vec<(String, Failure)>,
    pub offline: bool,
    /// Authors name no device id, as of a server before it recorded one (v0.3.18).
    pub strip_ids: bool,
    /// Nothing is sent of the permissions but the execute permission, as by an app of before them.
    pub strip_modes: bool,
}

impl Wrapped {
    pub fn new(inner: Arc<dyn Remote>) -> Self {
        Self {
            inner,
            uploads: AtomicUsize::new(0),
            downloads: AtomicUsize::new(0),
            break_downloads: false,
            commits: AtomicUsize::new(usize::MAX),
            lose_answers: false,
            extra_entries: Vec::new(),
            failing: Vec::new(),
            offline: false,
            strip_ids: false,
            strip_modes: false,
        }
    }
}

impl Remote for Wrapped {
    fn folders(&self) -> RemoteResult<Vec<FolderInfo>> {
        self.inner.folders()
    }
    fn create_folder(&self, request: &CreateFolder) -> RemoteResult<FolderInfo> {
        self.inner.create_folder(request)
    }
    fn update_folder(&self, folder: &str, request: &UpdateFolder) -> RemoteResult<FolderInfo> {
        self.inner.update_folder(folder, request)
    }
    fn removed_folders(&self) -> RemoteResult<Vec<String>> {
        self.inner.removed_folders()
    }
    fn delete_folder(&self, folder: &str) -> RemoteResult<()> {
        self.inner.delete_folder(folder)
    }
    fn changes(&self, folder: &str, query: &ChangesQuery) -> RemoteResult<ChangesResponse> {
        if self.offline {
            return Err(crate::RemoteError::Offline("not connected".into()));
        }
        let mut response = self.inner.changes(folder, query)?;
        response.changes.extend(self.extra_entries.iter().cloned());
        if self.strip_ids {
            for entry in &mut response.changes {
                entry.author.device_id.clear();
            }
        }
        Ok(response)
    }
    fn missing_content(&self, folder: &str, hashes: &[String]) -> RemoteResult<Vec<String>> {
        self.inner.missing_content(folder, hashes)
    }
    fn upload(
        &self,
        folder: &str,
        hash: &str,
        size: u64,
        content: Box<dyn Read + Send>,
    ) -> RemoteResult<()> {
        self.uploads.fetch_add(1, Ordering::SeqCst);
        self.inner.upload(folder, hash, size, content)
    }
    fn download(&self, folder: &str, hash: &str, into: &mut dyn Write) -> RemoteResult<()> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        if self.break_downloads {
            let mut bytes = Vec::new();
            self.inner.download(folder, hash, &mut bytes)?;
            let _ = into.write_all(&bytes[..bytes.len() / 2]);
            return Err(crate::RemoteError::Offline("broke off".into()));
        }
        self.inner.download(folder, hash, into)
    }
    fn commit(&self, folder: &str, request: &CommitRequest) -> RemoteResult<CommitResponse> {
        // one thread uses it, so nothing changes it in between
        let left = self.commits.load(Ordering::SeqCst);
        let Some(left) = left.checked_sub(1) else {
            return Err(crate::RemoteError::Offline("the connection broke".into()));
        };
        self.commits.store(left, Ordering::SeqCst);
        let fails = |path: &str| self.failing.iter().find(|(p, _)| p == path).map(|f| f.1);
        let mut sent = request.clone();
        sent.ops.retain(|op| fails(op.path()).is_none());
        if self.strip_modes {
            for op in &mut sent.ops {
                if let Op::Put { content, .. } | Op::Archive { content, .. } = op {
                    content.mode = None;
                }
            }
        }
        let mut response = self.inner.commit(folder, &sent)?;
        if response.refused.is_none() {
            let mut applied = response.results.into_iter();
            response.results = request
                .ops
                .iter()
                .map(|op| match fails(op.path()) {
                    Some(reason) => OpResult::Failed {
                        reason,
                        message: "injected".into(),
                    },
                    None => applied.next().expect("a result for each operation"),
                })
                .collect();
        }
        if self.lose_answers {
            return Err(crate::RemoteError::Offline("the answer was lost".into()));
        }
        Ok(response)
    }
    fn journal(&self, folder: &str, query: &JournalQuery) -> RemoteResult<JournalPart> {
        self.inner.journal(folder, query)
    }
    fn append_journal(
        &self,
        folder: &str,
        query: &JournalQuery,
        lines: Vec<u8>,
    ) -> RemoteResult<JournalPart> {
        let part = self.inner.append_journal(folder, query, lines)?;
        if self.lose_answers {
            return Err(crate::RemoteError::Offline("the answer was lost".into()));
        }
        Ok(part)
    }
    fn conflicts(&self, folder: &str) -> RemoteResult<Vec<Conflict>> {
        self.inner.conflicts(folder)
    }
    fn resolve(&self, folder: &str, conflict: &str, request: &ResolveRequest) -> RemoteResult<()> {
        self.inner.resolve(folder, conflict, request)
    }
    fn versions(&self, folder: &str, path: &str) -> RemoteResult<Vec<Version>> {
        let mut versions = self.inner.versions(folder, path)?;
        if self.strip_ids {
            for version in &mut versions {
                version.author.device_id.clear();
            }
        }
        Ok(versions)
    }
    fn versions_page(
        &self,
        folder: &str,
        path: &str,
        before: Option<&str>,
    ) -> RemoteResult<VersionList> {
        self.inner.versions_page(folder, path, before)
    }
    fn share_summary(&self, path: &str) -> RemoteResult<ShareSummary> {
        self.inner.share_summary(path)
    }
    fn restore(&self, folder: &str, request: &RestoreRequest) -> RemoteResult<Entry> {
        self.inner.restore(folder, request)
    }
    fn pending(&self, folder: &str, request: &PendingRequest) -> RemoteResult<()> {
        self.inner.pending(folder, request)
    }
    fn share_entries(&self, path: &str) -> RemoteResult<Vec<ShareEntry>> {
        self.inner.share_entries(path)
    }
    fn history(&self, folder: &str, before: Option<&str>) -> RemoteResult<ChangeList> {
        self.inner.history(folder, before)
    }
    fn change(
        &self,
        folder: &str,
        change: &str,
        after: Option<&str>,
    ) -> RemoteResult<ChangeDetail> {
        self.inner.change(folder, change, after)
    }
    fn revert_change(
        &self,
        folder: &str,
        change: &str,
        request: &RevertRequest,
    ) -> RemoteResult<RevertResponse> {
        self.inner.revert_change(folder, change, request)
    }
    fn report_device(&self, folder: &str, report: &DeviceReport) -> RemoteResult<()> {
        if self.offline {
            return Err(crate::RemoteError::Offline("not connected".into()));
        }
        self.inner.report_device(folder, report)
    }
    fn leave_folder(&self, folder: &str) -> RemoteResult<()> {
        self.inner.leave_folder(folder)
    }
    fn device_id(&self) -> String {
        self.inner.device_id()
    }
}

/// What a child process of [`scenarios::killed_at_every_step`] is told.
pub(crate) const CHILD_ENV: &str = "PINOHUB_SYNC_CHILD";

/// The child of [`scenarios::killed_at_every_step`]: synchronises and ends the process at the step
/// it is told. Does nothing in an ordinary test run.
pub fn crash_child() {
    let Ok(text) = std::env::var(CHILD_ENV) else {
        return;
    };
    let task: scenarios::ChildTask = serde_json::from_str(&text).expect("task");
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let remote = Arc::new(HttpRemote::new(&task.url, task.device.clone(), client));
    let mut config = EngineConfig::new(task.folder, task.root, task.state_db, task.device);
    config.quiet = Duration::ZERO;
    config.reserve_bytes = 0;
    let mut engine = Engine::open(config, remote).expect("open");
    let count = AtomicUsize::new(0);
    let stop_at = task.step;
    engine.set_observer(Arc::new(move |_: Step<'_>| {
        if count.fetch_add(1, Ordering::SeqCst) + 1 == stop_at {
            println!("{}", scenarios::STOPPED);
            std::io::stdout().flush().ok();
            // no destructor runs, as when the process is killed
            #[cfg(unix)]
            std::process::abort();
            #[cfg(not(unix))]
            std::process::exit(86);
        }
    }));
    engine.sync_once().expect("sync");
}

/// The name libtest knows a test by, from the module which declares it.
pub fn test_name(module: &str, name: &str) -> String {
    match module.split_once("::") {
        Some((_, inside)) => format!("{inside}::{name}"),
        None => name.to_owned(),
    }
}

/// Declares one test per scenario, against `$server` (an expression giving an
/// `Arc<dyn TestServer>`).
#[macro_export]
macro_rules! sync_scenarios {
    (@each $server:expr; $($name:ident,)*) => {
        $(
            #[test]
            fn $name() {
                $crate::testing::scenarios::$name($server);
            }
        )*
    };
    ($server:expr) => {
        $crate::sync_scenarios!(@each $server;
            large_changes_are_applied_and_can_be_undone,
            sends_of_one_entry_are_taken_back_together,
            emptied_folder_can_be_applied,
            incoming_deletions_can_be_refused,
            changes_close_in_time_are_one_entry,
            an_entry_is_taken_back,
            a_folder_is_put_back_to_a_point,
            devices_report_how_they_stand,
            share_entries_are_listed,
            an_edited_exclude_list_is_used,
            folder_gone_or_emptied_stops,
            storage_gone_stops,
            offline_edits_keep_both,
            offline_edits_latest_wins,
            edits_during_a_cycle_are_kept,
            lost_state_deletes_nothing,
            server_rollback_deletes_nothing,
            unusable_names_are_listed,
            first_sync_of_different_folders,
            no_space,
            file_being_written,
            share_overwrite_keeps_the_previous,
            clocks_do_not_matter,
            links_are_not_followed,
            bad_paths_are_refused,
            renames_are_not_resent,
            files_and_folders_swap,
            folders_and_excluded_leftovers,
            conflicts_can_be_resolved,
            obsidian_settings_do_not_conflict,
            excluding_does_not_delete,
            excluding_on_a_device_does_not_delete,
            conditions_delete_nothing,
            an_old_copy_left_out_does_not_win,
            pause_and_preview,
            confirmation_covers_only_what_was_shown,
            a_line_taken_out_is_watched,
            runner_follows_its_triggers,
            unread_share_writes_are_kept,
            share_rewrites_are_applied_and_can_be_undone,
            an_emptied_share_waits_and_keeps_what_is_added,
            interrupted_undo_is_finished,
            undo_keeps_later_edits,
            leftovers_do_not_stop_sync,
            case_renames_meet_edits,
            old_copies_do_not_win,
            folder_emptied_during_a_cycle,
            lost_requests_and_answers,
            choices_keep_names_apart,
            permissions_are_kept,
            a_storage_without_permissions_sends_none,
            a_received_file_is_read_again,
            a_rewrite_with_the_same_time_is_sent,
            a_held_folder_sends_and_deletes_nothing,
            a_hold_ends_a_transfer,
            a_file_being_written_is_not_deleted,
            taking_back_leaves_what_is_excluded,
            an_emptied_folder_with_left_out_files_waits,
            join_choice_decides_what_differs,
            undo_leaves_later_edits,
            cycles_end_between_files,
            server_failures_have_a_reason,
            share_is_counted_without_registering,
            preview_tells_the_differences,
            permission_alone_makes_no_conflict,
            the_execute_permission_is_not_lost,
            permissions_are_synchronised,
            permissions_of_two_devices_are_merged,
            permissions_converge,
            nothing_changes_right_after_an_update,
            a_storage_without_permissions_sends_nothing_again,
            versions_without_permissions_lose_no_content,
            a_server_without_permissions_is_not_sent_to_again,
            versions_come_in_pages,
            random_operations,
        );

        #[test]
        fn crash_child() {
            $crate::testing::crash_child();
        }

        #[test]
        fn killed_at_every_step() {
            let child = $crate::testing::test_name(module_path!(), "crash_child");
            $crate::testing::scenarios::killed_at_every_step($server, &child);
        }
    };
}
