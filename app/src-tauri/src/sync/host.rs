//! Nothing runs and nothing is asked of the server by itself while there is no folder. Every call here may block;
//! Tauri is not used here.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use pinohub_sync_core::protocol::api::{
    ChangesQuery, Choice, CreateFolder, ResolveRequest, RestoreRequest, RevertMode, RevertRequest,
    RevertResponse, UpdateFolder,
};
use pinohub_sync_core::protocol::exclude::{
    self, conditions, patterns, Excludes, Platform, DEFAULT_EXCLUDES,
};
use pinohub_sync_core::protocol::{
    app_settings, path as names, Author, Change, ChangeCounts, ChangeKind, ChangedFile,
    ConflictPolicy, Content, Device, EntryKind, FolderInfo, FolderSettings, ShareEntry,
};
use pinohub_sync_core::{
    check_new_root, outdated_apps, preview_listed, AddError, Apps, Engine, EngineConfig,
    EngineError, Gate, Hold, Interrupt, JoinChoice, Observer, Preview, Remote, RemoteError,
    Runner, Status, Step, SyncReport, Triggers,
};
use serde::{Deserialize, Serialize};

use super::detect;
use super::remote::{error_text, is_unsupported, lock, LinkRemote, NewFolder, Server};
use super::store::{usable_id, Record, Store, Unsettled};
use super::tree::{self, Level, Listing, Lists, Selection};
use super::view::{folder_view, state_of, who, Live, Me, Parts, ProblemView, State, SyncView, Who};

/// When a PC synchronises by itself: at an interval, and once local files have been still for a moment. A push and a
/// new connection ask for a cycle besides these.
pub(crate) const TRIGGERS: Triggers = Triggers {
    interval: Some(Duration::from_secs(10 * 60)),
    watch: Some(Duration::from_secs(3)),
};
const TICK: Duration = Duration::from_secs(30);
/// The wall clock ran ahead of the running time by this much: the PC slept.
const SLEPT: Duration = Duration::from_secs(60);
const TEXT_LIMIT: u64 = 256 * 1024;
const IMAGE_LIMIT: u64 = 10 * 1024 * 1024;
const REFUSED_FOLDER: &str = "このフォルダは同期できません";
const BAD_PATTERN: &str = "指定が正しくありません";
const OLD_SERVER: &str = "サーバーが未対応です";
const LIST_CHANGED: &str = "他のデバイスで指定が変わりました";
const HERE_CHANGED: &str = "このデバイスの指定が変わりました";
const UNCONFIRMED: &str = "サーバーに接続できないため、保存できたか確認できません";
const UNSETTLED: &str = "サーバーに接続できないため、前の保存を確認できません";
const STOPPED: &str = "同期停止中";
const GONE: &str = "同期フォルダがありません";
const NO_ACCESS: &str = "権限が必要";
const UNREADABLE: &str = "同期の設定を読み込めません";
const FIXED: &str = "アプリの設定は変更できません";

/// Called from the engines' threads.
pub(crate) type Changed = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct Options {
    /// `<data>/local/sync`
    pub dir: PathBuf,
    pub server: Arc<dyn Server>,
    /// This device's name at start ([`SyncHost::set_device_names`]), for the history and the names of copies.
    pub device: String,
    /// Its name on the tailnet; None: not known yet ([`EngineConfig::tailnet_name`]).
    pub tailnet_name: Option<String>,
    /// Neither it nor a folder around it is synchronised.
    pub home: Option<PathBuf>,
    /// Nothing in or around these is synchronised: Pinohub's own files, with its secrets.
    pub private: Vec<PathBuf>,
    pub triggers: Triggers,
    /// Files modified more recently than this are left for later.
    pub quiet: Duration,
    pub changed: Changed,
    pub gate: Gate,
    /// Whether the storage of a path is there and not being taken out. None (a PC): not asked.
    pub mounted: Option<Mounted>,
    /// Synchronise after the computer slept (a PC; Android has its own triggers).
    pub after_sleep: bool,
    /// Android: the storage the system runs from. A folder which is not on it is on a card: a sync may fill the
    /// card, and it can be taken out. None (a PC): room is left free wherever a folder is.
    pub system: Option<PathBuf>,
    /// The apps' common folder. None: 「アプリの設定」 is not offered.
    pub works: Option<PathBuf>,
    /// Android: what it says of the apps of 「アプリの設定」, asked whenever it matters. None (a PC): the common
    /// folder says it.
    pub phone_apps: Option<AskApps>,
}

pub(crate) type Mounted = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

pub(crate) type AskApps = Arc<dyn Fn() -> PhoneApps + Send + Sync>;

/// The apps are those of [`app_settings::PHONE_APPS`], told apart by the versions installed.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct PhoneApps {
    pub ready: Vec<String>,
    /// Left out until they are updated.
    pub outdated: Vec<String>,
}

struct Folder {
    id: String,
    app_settings: bool,
    record: Mutex<Record>,
    remote: Arc<LinkRemote>,
    live: Arc<Mutex<Live>>,
    /// None while the engine cannot be opened, or once it is being removed.
    runner: Mutex<Option<Runner>>,
    interrupt: Mutex<Interrupt>,
    /// Its cycles were asked to end, until [`SyncHost::resume`].
    quiesced: AtomicBool,
    /// Saving what is left out, one at a time: each save goes back to the lines which it found when it fails. Not
    /// one for all folders: a save waits for its folder's running cycle, which a large file keeps for hours.
    excluding: Mutex<()>,
}

#[derive(Clone, PartialEq, Eq)]
struct Names {
    device: String,
    tailnet: Option<String>,
}

struct Inner {
    options: Options,
    names: Mutex<Names>,
    store: Store,
    folders: Mutex<Vec<Arc<Folder>>>,
    /// Adding, one at a time.
    editing: Mutex<()>,
    /// Folders which the add dialog registered on the server and has not added: (id, path).
    registered: Mutex<Vec<(String, String)>>,
    /// The list of folders is there and could not be read: nothing is added and it is not written over.
    unreadable: AtomicBool,
    saving: Mutex<()>,
    ticking: AtomicBool,
    /// The names of the folders which were removed for all devices, to be told.
    removed: Mutex<Vec<String>>,
    /// The files of the folder whose tree was shown last, and which folder that is.
    tree: Mutex<Option<(String, Arc<Listing>)>>,
}

#[derive(Clone)]
pub(crate) struct SyncHost {
    inner: Arc<Inner>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Check {
    /// The folder is already synchronised by another device (registered on the server).
    pub exists: bool,
    pub local_files: u64,
    pub local_bytes: u64,
    /// False when the server cannot count the share's side without registering the folder.
    pub remote_known: bool,
    pub remote_files: u64,
    pub remote_bytes: u64,
    /// Compared only with a folder of the share which is registered (`exists`): paths with other contents on both
    /// sides, and the files which one side only has.
    pub different: u64,
    pub different_paths: Vec<String>,
    pub local_only: u64,
    pub remote_only: u64,
    pub local_only_bytes: u64,
    pub remote_only_bytes: u64,
    pub unsyncable: u64,
    /// The files of either side which are not synchronised.
    pub excluded: u64,
    /// The folder of the share when it is a sync folder already.
    pub id: Option<String>,
    /// Other synchronisation tools which keep the folder.
    pub tools: Vec<&'static str>,
    /// None: the folder of the share is not a sync folder yet.
    pub policy: Option<ConflictPolicy>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppSettingsCheck {
    /// The server has settings of another device.
    pub exists: bool,
    /// The files which only this device has, and which only the server has.
    pub upload: u64,
    pub download: u64,
    /// The files with other contents on both sides: one side's replaces the other's.
    pub different_paths: Vec<String>,
    /// The apps whose settings are left alone here, as their version is an older one.
    pub outdated: Vec<&'static str>,
    /// Other synchronisation tools which keep the apps' common folder.
    pub tools: Vec<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Chosen {
    /// For all devices; None: as the folder has it.
    pub all: Option<Vec<String>>,
    /// For this device besides.
    #[serde(default)]
    pub here: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExcludeLists {
    /// The folder's list, with conditions, and this device's own lines among them ([`tree::joined`]).
    pub list: Vec<String>,
    /// What the list starts as; this device's own lines stay.
    pub defaults: Vec<String>,
    /// The other devices whose app is of before the conditions: a condition in the folder's list stops them.
    pub outdated: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TreeView {
    pub levels: Vec<Level>,
    /// Besides the screen's own.
    pub conditions: Vec<String>,
    /// The device names which the list names.
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Excluded {
    pub files: u64,
    /// The device names which its list names.
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerFolder {
    pub id: String,
    pub name: String,
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    /// The devices which have it.
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerView {
    /// `ok`, `unset`, `unsupported`, `update_required` or `offline`.
    pub state: &'static str,
    /// This device's id, as in the lists of devices.
    pub me: String,
    pub folders: Vec<ServerFolder>,
    /// None: 「アプリの設定」 is not offered here.
    pub app_settings: Option<AppSettingsServer>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppSettingsServer {
    /// As [`ServerView::state`].
    pub state: &'static str,
    /// None: no device has started it.
    pub folder: Option<ServerFolder>,
}

impl From<FolderInfo> for ServerFolder {
    fn from(f: FolderInfo) -> Self {
        Self {
            name: folder_name(&f.path).to_owned(),
            id: f.id,
            path: f.path,
            files: f.files,
            bytes: f.bytes,
            devices: f.devices,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangeView {
    pub id: String,
    pub kind: ChangeKind,
    #[serde(flatten)]
    pub who: Who,
    pub at_ms: i64,
    pub counts: ChangeCounts,
    /// The first of its paths, and how many it has.
    pub path: String,
    pub files: u64,
    /// For an undo and for putting back: when the entry which it took back was made.
    pub target_ms: Option<i64>,
    /// The folder cannot be put back to right after it (see `Change::gap_after`).
    pub gap_after: bool,
}

/// Newest first.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangePage {
    pub changes: Vec<ChangeView>,
    /// What to ask the older ones with; None: there are no more.
    pub next: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangeFiles {
    pub change: ChangeView,
    pub files: Vec<ChangedFile>,
    /// What to ask the following files with; None: there are no more.
    pub next: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SideRef {
    pub hash: String,
    pub size: u64,
}

/// A side of None: there was no file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Compare {
    Text {
        before: Option<String>,
        after: Option<String>,
    },
    /// `data:` URLs.
    Image {
        before: Option<String>,
        after: Option<String>,
    },
    /// Neither: their sizes are all there is to show.
    Other,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListedFile {
    pub path: String,
    pub at_ms: i64,
    pub deleted: bool,
    #[serde(flatten)]
    pub who: Who,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VersionView {
    pub version: String,
    pub at_ms: i64,
    #[serde(flatten)]
    pub who: Who,
    /// None: the deletion.
    pub size: Option<u64>,
    pub current: bool,
}

/// Newest first.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Versions {
    pub versions: Vec<VersionView>,
    /// What to ask the older ones with; None: there are no more.
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Affected {
    pub path: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConflictSummary {
    pub id: String,
    pub path: String,
    pub at_ms: i64,
    #[serde(flatten)]
    pub who: Who,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Side {
    #[serde(flatten)]
    pub who: Who,
    pub time_ms: i64,
    pub size: u64,
    /// None: not a small text.
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConflictDetail {
    pub id: String,
    pub path: String,
    pub kept: Side,
    /// The current one; None: deleted.
    pub current: Option<Side>,
    pub current_version: Option<String>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn triggers_of(triggers: Triggers, paused: bool) -> Triggers {
    if paused {
        Triggers::default()
    } else {
        triggers
    }
}

fn engine_text(e: &EngineError) -> String {
    match e {
        EngineError::Stale => "内容が変わりました。もう一度確認してください".into(),
        EngineError::Remote(e) => error_text(e),
        EngineError::Config(_) => REFUSED_FOLDER.into(),
        EngineError::Io(_) => {
            crate::diag::warn("sync", &engine_kind(e));
            "ファイルを読み書きできません".into()
        }
        EngineError::Db(_) => "同期の状態を読み書きできません".into(),
    }
}

/// An error for the log: no file names.
fn engine_kind(e: &EngineError) -> String {
    match e {
        EngineError::Io(e) => format!("file error: {}", e.kind()),
        EngineError::Db(_) => "state database error".into(),
        EngineError::Config(_) => "the folder cannot be used".into(),
        EngineError::Remote(_) => "server error".into(),
        EngineError::Stale => "stale".into(),
    }
}

/// Returns whether the cycle came through.
fn apply(live: &mut Live, result: &Result<SyncReport, EngineError>) -> bool {
    live.running = false;
    live.transferred = 0;
    match result {
        Ok(report) => {
            // A cycle which ended early has not seen the folder's conflicts or its files
            let came_through = matches!(report.status, Status::UpToDate | Status::Syncing);
            let waits_here = matches!(&report.status, Status::NeedsConfirm(c) if c.direction != pinohub_sync_core::Direction::Share);
            if came_through || waits_here {
                live.conflicts = report.conflicts + u64::from(report.new_conflicts);
            }
            if came_through {
                live.problems.clone_from(&report.problems);
            }
            live.status = Some(report.status.clone());
            came_through
        }
        Err(e) => {
            live.status = Some(Status::Failed(engine_kind(e)));
            false
        }
    }
}

/// Returns whether the record is to be saved. 「最終同期」 is that of a cycle which left nothing to do (`complete`), so
/// that it does not say so while something fails every time.
fn note_cycle(record: &mut Record, complete: bool, server: &str, now: i64) -> bool {
    // The same server under another address: it has the folder
    let moved = !server.is_empty() && record.server != server;
    if moved {
        record.server = server.to_owned();
    }
    if !complete {
        return moved;
    }
    // not written again and again while files keep changing
    let synced = record
        .last_synced_ms
        .is_none_or(|at| moved || !(0..60_000).contains(&(now - at)));
    if synced {
        record.last_synced_ms = Some(now);
    }
    moved || synced
}

/// The PC slept between two ticks: the wall clock, which goes on while it sleeps, ran much further than the tick
/// takes. (The monotonic clock goes on too on some systems.)
fn slept(since_last_tick: Duration) -> bool {
    since_last_tick > TICK + SLEPT
}

fn log_line(status: &Status) -> Option<&'static str> {
    match status {
        Status::FolderMissing => Some("a folder or its marker is missing on this device"),
        Status::RemoteFolderMissing => Some("a folder is missing on the server"),
        Status::DiskFull => Some("not enough space"),
        Status::UpgradeRequired => Some("the server speaks another version of the protocol"),
        Status::Held(Hold::NoAccess) => Some("the access to all files is not granted"),
        Status::Failed(_) => Some("a cycle failed"),
        Status::NeedsConfirm(_) => Some("a large change waits for a person"),
        _ => None,
    }
}

fn overlaps(a: &str, b: &str) -> bool {
    let (a, b) = (names::path_key(a), names::path_key(b));
    a == b || names::is_under(&a, &b) || names::is_under(&b, &a)
}

fn folder_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// The folder as the file system has it; one which is not there yet is put below the nearest
/// which is. None: it is no folder.
fn resolve_folder(path: &Path) -> Option<PathBuf> {
    match fs::canonicalize(path) {
        Ok(real) => real.is_dir().then_some(real),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let name = path.file_name()?;
            Some(resolve_folder(path.parent()?)?.join(name))
        }
        Err(_) => None,
    }
}

/// An error for a line which is not a pattern.
fn excludes_of(all: &[String], here: &[String], names: &Names) -> Result<Excludes, String> {
    let device = exclude::Device {
        platform: Platform::current(),
        name: names.tailnet.clone(),
    };
    Excludes::new(all)
        .and_then(|list| list.and_conditions(all, &device))
        .and_then(|list| list.and_here(here))
        .map_err(|_| BAD_PATTERN.into())
}

/// Both lists as one which leaves out all that either does: without their `!` lines.
fn either(a: &[String], b: &[String]) -> Vec<String> {
    let lines = a.iter().chain(b.iter().filter(|l| !a.contains(l)));
    lines.filter(|l| !l.starts_with('!')).cloned().collect()
}

impl Unsettled {
    /// Whether the save is in the server's list `now`: as it writes it, or with what it changes and more besides,
    /// which another device wrote after it.
    fn written(&self, now: &[String]) -> bool {
        let added: Vec<_> = self.all.iter().filter(|line| !self.base.contains(line)).collect();
        let removed: Vec<_> = self.base.iter().filter(|line| !self.all.contains(line)).collect();
        now == self.all
            // a save which only moves lines about has nothing to be known by
            || (now != self.base
                && (!added.is_empty() || !removed.is_empty())
                && added.iter().all(|line| now.contains(line))
                && !removed.iter().any(|line| now.contains(line)))
    }

    /// This device's lines which go with `now`. Of a list which tells neither, those of both: they leave out more.
    fn lines(&self, now: &[String]) -> Vec<String> {
        if self.written(now) {
            self.here.clone()
        } else if now == self.base || self.here == self.before {
            self.before.clone()
        } else {
            either(&self.before, &self.here)
        }
    }
}

pub(crate) enum Mistake {
    Condition(conditions::Problem),
    /// A pattern which cannot be read.
    Pattern,
}

pub(crate) fn mistakes(list: &[String]) -> Vec<String> {
    let mut found: Vec<(usize, String)> = mistaken(list)
        .into_iter()
        .map(|(line, mistake)| match mistake {
            Mistake::Condition(problem) => (line, problem.to_string()),
            Mistake::Pattern => (line, "指定の誤り".into()),
        })
        .collect();
    found.sort();
    found
        .into_iter()
        .map(|(line, mistake)| format!("{line} 行目: {mistake}"))
        .collect()
}

/// As [`mistakes`], for `3pino-works sync`, which says them in its own words.
pub(crate) fn mistaken(list: &[String]) -> Vec<(usize, Mistake)> {
    // `this:` is the screen's own condition; only alone
    let ours = |line: &str| {
        let head = line.split_once(':').map(|(head, _)| head.trim());
        head.is_some_and(|head| head.eq_ignore_ascii_case(tree::THIS))
    };
    let mut found: Vec<(usize, Mistake)> = conditions::check(list)
        .into_iter()
        .filter(|issue| {
            !matches!(&issue.problem, conditions::Problem::UnknownCondition(word)
                if word.eq_ignore_ascii_case(tree::THIS) && ours(&list[issue.line - 1]))
        })
        .map(|issue| (issue.line, Mistake::Condition(issue.problem)))
        .collect();
    for rule in conditions::rules(list) {
        if Excludes::new(std::slice::from_ref(&rule.pattern)).is_err() {
            found.push((rule.index + 1, Mistake::Pattern));
        }
    }
    found.sort_by_key(|(line, _)| *line);
    found
}

/// `excluded`: what it is to be. `condition` `""`: all devices.
pub(crate) fn turn(
    list: &[String],
    condition: &str,
    path: &str,
    dir: bool,
    excluded: bool,
) -> Result<Vec<String>, String> {
    let condition = match Selection::parse(condition) {
        Some(Selection::All) => None,
        Some(Selection::Of(condition)) => Some(condition),
        None => return Err(BAD_PATTERN.into()),
    };
    let (all, here) = tree::parted(list);
    // the two are changed apart, so that no line gets into the other's part
    let turned = match condition {
        Some(c) if c.same(&tree::this()) => {
            tree::turn(&here, None, path, dir, excluded).map(|here| tree::joined(&all, &here))
        }
        c => tree::turn(&all, c.as_ref(), path, dir, excluded).map(|all| tree::joined(&all, &here)),
    };
    turned.map_err(|_| BAD_PATTERN.into())
}

/// Why a list is not known to be written.
enum WriteError {
    /// The server has the list which it had.
    Refused(String),
    /// The request may have arrived: only the server's list tells.
    Unknown(String),
}

impl From<WriteError> for String {
    fn from(e: WriteError) -> Self {
        match e {
            WriteError::Refused(text) | WriteError::Unknown(text) => text,
        }
    }
}

/// Writes a folder's list, only while the folder still has `base`. A server which does not keep such a list, or
/// does not know its conditions, is said to be too old.
fn write_list(
    remote: &LinkRemote,
    info: &FolderInfo,
    all: &[String],
    base: &[String],
) -> Result<FolderInfo, WriteError> {
    if conditions::has_conditions(all) && !info.conditions {
        return Err(WriteError::Refused(OLD_SERVER.into()));
    }
    let request = UpdateFolder {
        settings: FolderSettings {
            ignore: Some(all.to_vec()),
            ..info.settings.clone()
        },
        base: Some(base.to_vec()),
    };
    let written = remote
        .update_folder(&info.id, &request)
        .map_err(|e| match e {
            RemoteError::Stale => WriteError::Refused(LIST_CHANGED.into()),
            RemoteError::FolderNotFound
            | RemoteError::UpgradeRequired
            | RemoteError::Api {
                status: 400..=499, ..
            } => WriteError::Refused(error_text(&e)),
            e => WriteError::Unknown(error_text(&e)),
        })?;
    if patterns(&written.settings) != all {
        return Err(WriteError::Refused(OLD_SERVER.into()));
    }
    Ok(written)
}

/// A folder's list as the server has it now; None: it cannot be asked.
fn shared_list(folder: &Folder) -> Option<Vec<String>> {
    let found = folder.remote.folders().ok()?;
    let found = found.into_iter().find(|f| f.id == folder.id)?;
    let list = patterns(&found.settings);
    // what is shown while the server is away
    lock(&folder.remote.heard).folder = Some(found);
    Some(list)
}

fn server_files(remote: &dyn Remote, id: &str, listing: &mut Listing) -> Result<(), String> {
    let mut entries = BTreeMap::new();
    let mut query = ChangesQuery::default();
    loop {
        let response = remote.changes(id, &query).map_err(|e| error_text(&e))?;
        for entry in response.changes {
            entries.insert(entry.path.clone(), entry);
        }
        if !response.more || response.next <= query.since {
            break;
        }
        query.since = response.next;
    }
    for (path, entry) in entries {
        match entry.kind {
            EntryKind::File => listing.insert(&path, Some(entry.content.map_or(0, |c| c.size))),
            EntryKind::Dir => listing.insert(&path, None),
            EntryKind::Deleted | EntryKind::Unknown => {}
        }
    }
    Ok(())
}

struct Capped {
    bytes: Vec<u8>,
    limit: u64,
}

impl Capped {
    fn new(limit: u64) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
        }
    }
}

impl Write for Capped {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if (self.bytes.len() + bytes.len()) as u64 > self.limit {
            return Err(io::Error::other("too large"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn image_type(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        _ => return None,
    })
}

fn as_text(bytes: Vec<u8>) -> Option<String> {
    String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
}

impl Inner {
    fn find(&self, id: &str) -> Option<Arc<Folder>> {
        lock(&self.folders).iter().find(|f| f.id == id).cloned()
    }

    fn all(&self) -> Vec<Arc<Folder>> {
        lock(&self.folders).clone()
    }

    fn changed(&self) {
        (self.options.changed)();
    }

    fn me(&self) -> Me {
        Me {
            id: self.options.server.device_id(),
            name: lock(&self.names).device.clone(),
        }
    }

    fn save(&self) -> Result<(), String> {
        if self.unreadable.load(Ordering::SeqCst) {
            return Err(UNREADABLE.into());
        }
        let _saving = lock(&self.saving);
        let (mut settings, mut records) = (None, Vec::new());
        for folder in self.all() {
            let record = lock(&folder.record).clone();
            if folder.app_settings {
                settings = Some(record);
            } else {
                records.push(record);
            }
        }
        self.store.save(&records)?;
        // Nothing is written for a PC which does not synchronise them
        self.store.save_app_settings(settings.as_ref())
    }

    /// Also called again while the list could not be read.
    fn load(self: &Arc<Self>) {
        let loaded = self.store.load().and_then(|records| {
            let settings = match &self.options.works {
                Some(_) => self.store.load_app_settings()?,
                None => None,
            };
            Ok((records, settings))
        });
        let (records, settings) = match loaded {
            Ok(loaded) => loaded,
            Err(kind) => {
                if !self.unreadable.swap(true, Ordering::SeqCst) {
                    crate::diag::warn("sync", &format!("cannot read the folders: {kind}"));
                }
                return;
            }
        };
        let settings = settings
            .zip(self.options.works.clone())
            .map(|(mut record, works)| {
                // where the apps keep their settings now
                record.root = works;
                self.new_folder(record, true)
            });
        let folders: Vec<_> = records
            .into_iter()
            .map(|r| self.new_folder(r, false))
            .chain(settings)
            .collect();
        lock(&self.folders).clone_from(&folders);
        // Before the folders start: what they tell reads the list again while this is set
        self.unreadable.store(false, Ordering::SeqCst);
        if !folders.is_empty() {
            self.tick();
        }
        for folder in folders {
            if lock(&folder.record).removing {
                let inner = self.clone();
                thread::spawn(move || inner.finish_removal(&folder));
            } else {
                self.launch(&folder);
            }
        }
    }

    fn retry_load(self: &Arc<Self>) {
        if !self.unreadable.load(Ordering::SeqCst) {
            return;
        }
        // Skipped while another one is at it (this is also called from what that one tells)
        let Ok(_editing) = self.editing.try_lock() else {
            return;
        };
        if self.unreadable.load(Ordering::SeqCst) {
            self.load();
        }
    }

    /// What the add dialog registered and does not add is unregistered (files stay), but for the folder of `keep`.
    fn unregister(&self, keep: Option<&str>) {
        let (kept, others): (Vec<_>, Vec<_>) = std::mem::take(&mut *lock(&self.registered))
            .into_iter()
            .partition(|(_, path)| keep == Some(path.as_str()));
        lock(&self.registered).extend(kept);
        let remote = LinkRemote::new(self.options.server.clone());
        for (id, _) in others {
            if self.find(&id).is_none() {
                if let Err(e) = remote.delete_folder(&id) {
                    crate::diag::warn("sync", &format!("a folder stays registered: {e}"));
                }
            }
        }
    }

    fn new_folder(&self, record: Record, app_settings: bool) -> Arc<Folder> {
        let remote = if app_settings {
            LinkRemote::app_settings
        } else {
            LinkRemote::new
        };
        Arc::new(Folder {
            id: record.id.clone(),
            app_settings,
            record: Mutex::new(record),
            remote: Arc::new(remote(self.options.server.clone())),
            live: Arc::default(),
            runner: Mutex::new(None),
            interrupt: Mutex::default(),
            quiesced: AtomicBool::new(false),
            excluding: Mutex::default(),
        })
    }

    fn config(&self, id: &str, root: &Path, app_settings: bool) -> EngineConfig {
        let names = lock(&self.names).clone();
        let mut config = EngineConfig::new(id, root, self.store.state_db(id), names.device);
        config.tailnet_name = names.tailnet;
        config.app_settings = app_settings;
        if let Some(ask) = self.options.phone_apps.clone() {
            config.apps = Apps::phone(move || ask().ready);
        }
        config.quiet = self.options.quiet;
        config.gate = self.options.gate.clone();
        if self.options.system.as_ref().is_some_and(|system| !root.starts_with(system)) {
            config.reserve_bytes = 0;
            config.removable = true;
            if let Some(mounted) = self.options.mounted.clone() {
                let (gate, root) = (config.gate.clone(), root.to_owned());
                config.gate = Gate::new(move || {
                    if mounted(&root) {
                        gate.held()
                    } else {
                        Some(Hold::Absent)
                    }
                });
            }
        }
        config
    }

    fn older_apps(&self, root: &Path) -> Vec<&'static str> {
        match &self.options.phone_apps {
            Some(ask) => {
                let outdated = ask().outdated;
                app_settings::PHONE_APPS
                    .into_iter()
                    .filter(|app| outdated.iter().any(|o| o == app))
                    .collect()
            }
            None => outdated_apps(root),
        }
    }

    fn launch(self: &Arc<Self>, folder: &Arc<Folder>) {
        let mut slot = lock(&folder.runner);
        if slot.is_some() || lock(&folder.record).removing {
            return;
        }
        let (root, ignore) = {
            let record = lock(&folder.record);
            (record.root.clone(), record.ignore.clone())
        };
        let mut config = self.config(&folder.id, &root, folder.app_settings);
        config.ignore_here = ignore;
        match Engine::open(config, folder.remote.clone()) {
            Ok(engine) => *slot = Some(self.run(folder, engine)),
            Err(e) => {
                crate::diag::warn(
                    "sync",
                    &format!("a folder cannot be opened: {}", engine_kind(&e)),
                );
                lock(&folder.live).status = Some(Status::Failed(engine_kind(&e)));
                drop(slot);
                self.changed();
            }
        }
    }

    fn run(self: &Arc<Self>, folder: &Arc<Folder>, mut engine: Engine) -> Runner {
        let paused = lock(&folder.record).paused;
        // A large change which waited when Pinohub ended is shown before the first cycle
        if let Ok(Some(change)) = engine.pending_confirmation() {
            lock(&folder.live).status = Some(Status::NeedsConfirm(change));
        }
        engine.set_observer(self.observer(folder));
        *lock(&folder.interrupt) = engine.interrupt_handle();
        let (weak, id) = (Arc::downgrade(self), folder.id.clone());
        let runner = Runner::start(
            engine,
            triggers_of(self.options.triggers, paused),
            move |result| {
                if let Some(inner) = Weak::upgrade(&weak) {
                    inner.reported(&id, result);
                }
            },
        );
        runner.run(move |engine| {
            if let Err(e) = engine.set_paused(paused) {
                crate::diag::warn("sync", &format!("cannot pause: {}", engine_kind(&e)));
            }
        });
        if !paused {
            runner.sync_now();
        }
        runner
    }

    fn observer(&self, folder: &Folder) -> Observer {
        let live = folder.live.clone();
        let changed = self.options.changed.clone();
        let told = Mutex::new(Instant::now());
        Arc::new(move |step: Step<'_>| {
            let transfer = matches!(step, Step::Uploading(_) | Step::Downloading(_));
            let changes = transfer
                || matches!(
                    step,
                    Step::Committing
                        | Step::Replacing(_)
                        | Step::Removing(_)
                        | Step::SettingAside(_)
                        | Step::MadeDir(_)
                        | Step::Renaming(_)
                );
            if !changes {
                return;
            }
            let first = {
                let mut live = lock(&live);
                let first = !live.running;
                live.running = true;
                live.transferred = live.transferred.saturating_add(u32::from(transfer));
                first
            };
            let mut told = lock(&told);
            if first || told.elapsed() >= Duration::from_millis(500) {
                *told = Instant::now();
                changed();
            }
        })
    }

    fn reported(self: &Arc<Self>, id: &str, result: Result<SyncReport, EngineError>) {
        let Some(folder) = self.find(id) else {
            return;
        };
        let (before, came_through) = {
            let mut live = lock(&folder.live);
            let before = live.status.as_ref().and_then(log_line);
            (before, apply(&mut live, &result))
        };
        let after = lock(&folder.live).status.as_ref().and_then(log_line);
        if let Some(line) = after.filter(|line| Some(*line) != before) {
            crate::diag::warn("sync", line);
        }
        if matches!(&result, Ok(r) if r.status == Status::RemoteFolderMissing) {
            self.check_removed(&folder);
        }
        if came_through {
            let complete = matches!(&result, Ok(r) if r.status == Status::UpToDate);
            // Outside the record's lock: it asks the connection
            let server = self.options.server.url();
            let due = note_cycle(&mut lock(&folder.record), complete, &server, now_ms());
            if due {
                if let Err(e) = self.save() {
                    crate::diag::warn("sync", &e);
                }
            }
        }
        self.check_undo(&folder);
        let host = SyncHost {
            inner: self.clone(),
        };
        host.settle_later(&folder);
        self.changed();
    }

    fn outdated(&self, info: &FolderInfo) -> Vec<String> {
        let own = self.options.server.device_id();
        info.devices
            .iter()
            .filter(|d| d.outdated && d.id != own)
            .map(|d| d.name.clone())
            .collect()
    }

    /// Stops a folder which was removed for all devices; its files stay. A folder which the server
    /// only does not know (another server, or one set back) is kept.
    fn check_removed(self: &Arc<Self>, folder: &Arc<Folder>) {
        // 「アプリの設定」 stays; 「開始」 is offered again
        if folder.app_settings {
            return;
        }
        let server = self.options.server.url();
        let (same, name) = {
            let record = lock(&folder.record);
            (
                record.server == server && !record.removing,
                folder_name(&record.path).to_owned(),
            )
        };
        let removed = same
            && folder
                .remote
                .removed_folders()
                .is_ok_and(|ids| ids.contains(&folder.id));
        if !removed {
            return;
        }
        // Not on the engine's thread, which the removal waits for
        let (host, id) = (
            SyncHost {
                inner: self.clone(),
            },
            folder.id.clone(),
        );
        thread::spawn(move || {
            if host.remove(&id).is_ok() {
                lock(&host.inner.removed).push(name);
                host.inner.changed();
            }
        });
    }

    fn check_undo(self: &Arc<Self>, folder: &Arc<Folder>) {
        if !lock(&folder.record).reverting {
            return;
        }
        // The engine is asked on its thread, which this may be: not waited for
        let (inner, held) = (Arc::downgrade(self), folder.clone());
        if let Some(runner) = &*lock(&folder.runner) {
            runner.run(move |engine| {
                if let (Ok(false), Some(inner)) = (engine.undo_waits(), inner.upgrade()) {
                    inner.note_undo(&held, false);
                    inner.changed();
                }
            });
        }
    }

    fn note_undo(&self, folder: &Folder, reverting: bool) {
        {
            let mut record = lock(&folder.record);
            record.reverting = reverting;
        }
        if let Err(e) = self.save() {
            crate::diag::warn("sync", &e);
        }
    }

    fn finish_removal(&self, folder: &Arc<Folder>) {
        let runner = lock(&folder.runner).take();
        let engine = runner.and_then(|runner| {
            // No further cycle starts while the running one is waited for
            runner.set_triggers(Triggers::default());
            let (live, changed) = (folder.live.clone(), self.options.changed.clone());
            // The running cycle ends at the next file
            runner.interrupt_then(move |engine| {
                let _ = engine.set_paused(true);
                lock(&live).pausing = false;
                changed();
            });
            runner.stop()
        });
        let record = lock(&folder.record).clone();
        let engine = engine.or_else(|| {
            let config = self.config(&record.id, &record.root, folder.app_settings);
            Engine::open(config, folder.remote.clone()).ok()
        });
        if let Some(Err(e)) = engine.map(Engine::remove) {
            crate::diag::warn(
                "sync",
                &format!("a folder was not left cleanly: {}", engine_kind(&e)),
            );
        }
        if Store::marker_is(&record.root, &record.id) {
            let _ = fs::remove_file(record.root.join(names::MARKER_DIR).join("folder.json"));
        }
        if let Err(e) = self.store.remove_state(&record.id) {
            crate::diag::warn("sync", &e);
        }
        lock(&self.folders).retain(|f| !Arc::ptr_eq(f, folder));
        if let Err(e) = self.save() {
            crate::diag::warn("sync", &e);
        }
        self.changed();
    }

    fn tick(self: &Arc<Self>) {
        if !self.options.after_sleep || self.ticking.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        thread::spawn(move || {
            let mut wall = SystemTime::now();
            loop {
                thread::sleep(TICK);
                let Some(inner) = Weak::upgrade(&weak) else {
                    return;
                };
                let now = SystemTime::now();
                let woke = slept(now.duration_since(wall).unwrap_or_default());
                wall = now;
                if woke {
                    SyncHost { inner }.sync_now(None);
                }
            }
        });
    }
}

impl SyncHost {
    /// The folders synchronise at start.
    pub fn start(options: Options) -> Self {
        let store = Store {
            dir: options.dir.clone(),
        };
        let names = Names {
            device: options.device.clone(),
            tailnet: options.tailnet_name.clone(),
        };
        let inner = Arc::new(Inner {
            options,
            names: Mutex::new(names),
            store,
            folders: Mutex::default(),
            editing: Mutex::default(),
            registered: Mutex::default(),
            unreadable: AtomicBool::new(false),
            saving: Mutex::default(),
            ticking: AtomicBool::new(false),
            removed: Mutex::default(),
            tree: Mutex::default(),
        });
        inner.load();
        Self { inner }
    }

    pub fn view(&self) -> SyncView {
        self.inner.retry_load();
        let url = self.inner.options.server.url();
        let folders: Vec<_> = self
            .inner
            .all()
            .iter()
            .map(|folder| {
                // Before the others: a runner is started while its lock is held
                let watch_failed = lock(&folder.runner)
                    .as_ref()
                    .is_some_and(Runner::watch_failed);
                let record = lock(&folder.record);
                let live = lock(&folder.live);
                let heard = lock(&folder.remote.heard);
                let outdated = if folder.app_settings {
                    self.inner.older_apps(&record.root)
                } else {
                    Vec::new()
                };
                folder_view(
                    Parts {
                        record: &record,
                        live: &live,
                        heard: heard.folder.as_ref(),
                        unsupported: heard.unsupported,
                        watch_failed,
                        app_settings: folder.app_settings,
                        outdated,
                    },
                    &url,
                    self.inner.options.home.as_deref(),
                )
            })
            .collect();
        SyncView {
            attention: folders.iter().map(|f| f.attention()).sum(),
            folders,
            unreadable: self.inner.unreadable.load(Ordering::SeqCst),
        }
    }

    /// For the diagnostic log: states and counts, no names and no paths.
    pub fn diagnose(&self) -> String {
        let view = self.view();
        if view.unreadable {
            return "the list of folders cannot be read\n".into();
        }
        if view.folders.is_empty() {
            return "no folders\n".into();
        }
        let now = now_ms();
        view.folders
            .iter()
            .zip(1..)
            .map(|(f, n)| {
                let last = f.last_synced_ms.map_or_else(
                    || "never".into(),
                    |at| format!("{} s ago", (now - at) / 1000),
                );
                format!(
                    "folder {n}: {:?}, conflicts {}, problems {}, waiting {}, last complete cycle {last}\n",
                    f.state,
                    f.conflicts,
                    f.problems,
                    f.confirm.is_some(),
                )
            })
            .collect()
    }

    /// [`Self::sync_now`], and waits until the cycles which it asked for have ended.
    pub fn sync_and_wait(&self, id: Option<&str>) {
        self.sync_now(id);
        for folder in self.inner.all() {
            if id.is_none_or(|id| id == folder.id) {
                // a runner takes this up after the cycle which was asked for
                let _ = self.ask(&folder, |_| ());
                // Here too: Android may stop the process once this returns
                if lock(&folder.record).unsettled.is_some() {
                    let _excluding = lock(&folder.excluding);
                    if let Err(e) = self.settle(&folder) {
                        crate::diag::info("sync", &format!("a save stays unconfirmed: {e}"));
                    }
                }
            }
        }
    }

    /// Whether every file of a folder can be seen: without that, what is listed or compared is not what is there.
    fn check_access(&self) -> Result<(), String> {
        match self.inner.options.gate.held() {
            Some(Hold::NoAccess) => Err(NO_ACCESS.into()),
            _ => Ok(()),
        }
    }

    /// The device was renamed, or its name on the tailnet is known now: the folders go by the new one, and are
    /// looked at again.
    pub fn set_device_names(&self, device: String, tailnet: Option<String>) {
        let names = Names { device, tailnet };
        {
            let mut kept = lock(&self.inner.names);
            if *kept == names {
                return;
            }
            kept.clone_from(&names);
        }
        for folder in self.inner.all() {
            // waits for an engine which is being opened: it gets the new names then
            if let Some(runner) = &*lock(&folder.runner) {
                let names = names.clone();
                runner.run(move |engine| engine.set_device_names(names.device, names.tailnet));
            }
        }
        self.inner.changed();
        self.sync_now(None);
    }

    /// None: all folders. An engine which could not be opened is tried again.
    pub fn sync_now(&self, id: Option<&str>) {
        for folder in self.inner.all() {
            if id.is_some_and(|id| id != folder.id) {
                continue;
            }
            let running = match &*lock(&folder.runner) {
                Some(runner) => {
                    runner.sync_now();
                    true
                }
                None => false,
            };
            if !running {
                self.inner.launch(&folder);
            }
        }
    }

    fn folder(&self, id: &str) -> Result<Arc<Folder>, String> {
        self.inner.find(id).ok_or_else(|| GONE.to_owned())
    }

    pub fn root_of(&self, id: &str) -> Result<PathBuf, String> {
        Ok(lock(&self.folder(id)?.record).root.clone())
    }

    pub fn set_paused(&self, id: &str, paused: bool) -> Result<(), String> {
        let folder = self.folder(id)?;
        lock(&folder.record).paused = paused;
        self.inner.save()?;
        if let Some(runner) = &*lock(&folder.runner) {
            lock(&folder.live).pausing = paused;
            let (live, changed) = (folder.live.clone(), self.inner.options.changed.clone());
            let task = move |engine: &mut Engine| {
                if let Err(e) = engine.set_paused(paused) {
                    crate::diag::warn("sync", &format!("cannot pause: {}", engine_kind(&e)));
                }
                if paused {
                    lock(&live).pausing = false;
                    changed();
                }
            };
            // Switching off ends the running cycle at the next file
            if paused {
                runner.interrupt_then(task);
            } else {
                runner.run(task);
            }
            runner.set_triggers(triggers_of(self.inner.options.triggers, paused));
            if !paused {
                runner.sync_now();
            }
        }
        self.inner.changed();
        Ok(())
    }

    /// A setting on the server: the same for every device.
    pub fn set_policy(&self, id: &str, policy: ConflictPolicy) -> Result<(), String> {
        let folder = self.folder(id)?;
        let info = folder
            .remote
            .folders()
            .map_err(|e| error_text(&e))?
            .into_iter()
            .find(|f| f.id == id)
            .ok_or("フォルダが見つかりません")?;
        // The list of what is not synchronised stays as the server has it
        let settings = FolderSettings {
            conflict: policy,
            ignore: None,
            ..info.settings
        };
        let request = UpdateFolder {
            settings,
            base: None,
        };
        folder
            .remote
            .update_folder(id, &request)
            .map_err(|e| error_text(&e))?;
        self.inner.changed();
        self.sync_now(Some(id));
        Ok(())
    }

    /// Runs `task` with a folder's engine once no cycle runs, and waits for it.
    fn ask<T: Send + 'static>(
        &self,
        folder: &Folder,
        task: impl FnOnce(&mut Engine) -> T + Send + 'static,
    ) -> Result<T, String> {
        let (answer, wait) = mpsc::channel();
        match &*lock(&folder.runner) {
            Some(runner) => runner.run(move |engine| {
                let _ = answer.send(task(engine));
            }),
            None => return Err(STOPPED.into()),
        }
        wait.recv().map_err(|_| STOPPED.to_owned())
    }

    pub fn approve(&self, id: &str, token: &str) -> Result<(), String> {
        let folder = self.folder(id)?;
        let token = token.to_owned();
        let approved = self.ask(&folder, move |engine| engine.approve(&token))?;
        if approved.is_ok() {
            lock(&folder.live).status = Some(Status::Syncing);
            self.inner.changed();
        }
        self.sync_now(Some(id));
        approved.map_err(|e| engine_text(&e))
    }

    /// False: it is not complete yet, and is finished by the cycles which follow.
    pub fn revert(&self, id: &str, token: &str) -> Result<bool, String> {
        let folder = self.folder(id)?;
        let token = token.to_owned();
        let (inner, held) = (Arc::downgrade(&self.inner), folder.clone());
        // On the engine's thread, so that no cycle ends between these
        let reverted = self.ask(&folder, move |engine| {
            let Some(inner) = inner.upgrade() else {
                return engine.revert(&token).map(|_| false);
            };
            // Written down first: it is said also after Pinohub ended half way
            inner.note_undo(&held, true);
            match engine.revert(&token) {
                Ok(report) => {
                    let waits = engine.undo_waits().unwrap_or(true);
                    inner.note_undo(&held, waits);
                    inner.reported(&held.id, Ok(report));
                    Ok(!waits)
                }
                Err(e) => {
                    let waits = engine.undo_waits().unwrap_or(true);
                    inner.note_undo(&held, waits);
                    Err(e)
                }
            }
        })?;
        reverted.map_err(|e| {
            self.sync_now(Some(id));
            engine_text(&e)
        })
    }

    /// 「同期を解除」: this device stops; the files stay here and on the server. A running cycle is waited for.
    pub fn remove(&self, id: &str) -> Result<JoinHandle<()>, String> {
        let folder = self.folder(id)?;
        if folder.app_settings {
            return Err(FIXED.into());
        }
        {
            let mut record = lock(&folder.record);
            if record.removing {
                return Err(STOPPED.into());
            }
            record.removing = true;
        }
        if let Err(e) = self.inner.save() {
            lock(&folder.record).removing = false;
            return Err(e);
        }
        // Until the running cycle, if any, has ended
        lock(&folder.live).pausing = lock(&folder.runner).is_some();
        self.inner.changed();
        let inner = self.inner.clone();
        Ok(thread::spawn(move || inner.finish_removal(&folder)))
    }

    /// Changes nothing, here or on the server.
    pub fn check_app_settings(&self) -> Result<AppSettingsCheck, String> {
        self.check_access()?;
        let root = self.inner.options.works.clone().ok_or(REFUSED_FOLDER)?;
        let remote = LinkRemote::app_settings(self.inner.options.server.clone());
        let folders = remote.folders().map_err(|e| error_text(&e))?;
        let existing = folders.into_iter().find(|f| f.path == app_settings::PATH);
        let found = if root.is_dir() {
            let id = existing.as_ref().map_or("new", |f| f.id.as_str());
            let config = self.inner.config(id, &root, true);
            match &existing {
                Some(_) => preview_listed(&config, &remote, None),
                None => preview_listed(&config, &NewFolder, None),
            }
            .map_err(|e| engine_text(&e))?
        } else {
            Preview {
                remote_only: existing.as_ref().map_or(0, |f| f.files),
                ..Preview::default()
            }
        };
        Ok(AppSettingsCheck {
            exists: existing.is_some_and(|f| f.files > 0),
            upload: found.local_only,
            download: found.remote_only,
            different_paths: found.different_paths,
            outdated: self.inner.older_apps(&root),
            tools: detect::other_tools(&root, &detect::onedrive_folders()),
        })
    }

    /// `choice`: whose content is taken where the two differ; what is replaced stays in the history. None: the screen
    /// showed that the server has no settings. Returns false when it has some by now, and nothing was started. Also
    /// used again, once what it synchronised with is gone.
    pub fn start_app_settings(&self, choice: Option<JoinChoice>) -> Result<bool, String> {
        let _editing = lock(&self.inner.editing);
        if self.inner.unreadable.load(Ordering::SeqCst) {
            return Err(UNREADABLE.into());
        }
        self.check_access()?;
        let root = self.inner.options.works.clone().ok_or(REFUSED_FOLDER)?;
        let current = self.inner.all().into_iter().find(|f| f.app_settings);
        if current.as_ref().is_some_and(|folder| !self.lost(folder)) {
            return Err("追加済みです".into());
        }
        let remote = LinkRemote::app_settings(self.inner.options.server.clone());
        let folders = remote.folders().map_err(|e| error_text(&e))?;
        let info = match folders.into_iter().find(|f| f.path == app_settings::PATH) {
            Some(info) => info,
            None => {
                let request = CreateFolder {
                    path: app_settings::PATH.to_owned(),
                    settings: FolderSettings {
                        conflict: ConflictPolicy::Latest,
                        ..FolderSettings::default()
                    },
                };
                remote.create_folder(&request).map_err(|e| error_text(&e))?
            }
        };
        if !usable_id(&info.id) {
            return Err("サーバーのフォルダを使えません".into());
        }
        if choice.is_none() && info.files > 0 {
            return Ok(false);
        }
        // What stopped is left only once the server answered
        if let Some(folder) = current {
            lock(&folder.record).removing = true;
            self.inner.finish_removal(&folder);
        }
        fs::create_dir_all(&root).map_err(|_| "フォルダを作成できません")?;
        // A marker of a record which was lost: nothing else synchronises this folder
        if !Store::marker_is(&root, &info.id) {
            let _ = fs::remove_file(root.join(names::MARKER_DIR).join("folder.json"));
        }
        self.inner.store.remove_state(&info.id)?;
        let record = Record {
            id: info.id.clone(),
            path: app_settings::PATH.to_owned(),
            root: root.clone(),
            server: self.inner.options.server.url(),
            paused: false,
            removing: false,
            reverting: false,
            added_ms: now_ms(),
            last_synced_ms: None,
            ignore: Vec::new(),
            unsettled: None,
        };
        let folder = self.inner.new_folder(record, true);
        let config = self.inner.config(&info.id, &root, true);
        let engine = Engine::add(config, folder.remote.clone())
            .and_then(|mut engine| {
                engine.set_join_choice(choice.unwrap_or(JoinChoice::Download))?;
                Ok(engine)
            })
            .map_err(|e| {
                if Store::marker_is(&root, &info.id) {
                    let _ = fs::remove_file(root.join(names::MARKER_DIR).join("folder.json"));
                }
                engine_text(&e)
            })?;
        lock(&self.inner.folders).push(folder.clone());
        if let Err(e) = self.inner.save() {
            lock(&self.inner.folders).retain(|f| !Arc::ptr_eq(f, &folder));
            let _ = engine.remove();
            return Err(e);
        }
        lock(&folder.remote.heard).folder = Some(info);
        let runner = self.inner.run(&folder, engine);
        *lock(&folder.runner) = Some(runner);
        self.inner.tick();
        self.inner.changed();
        Ok(true)
    }

    /// Whether what a folder synchronised with is gone (the server's folder, or the marker here): it stays
    /// stopped until it is started anew.
    fn lost(&self, folder: &Folder) -> bool {
        let url = self.inner.options.server.url();
        let record = lock(&folder.record);
        let live = lock(&folder.live);
        let unsupported = lock(&folder.remote.heard).unsupported;
        matches!(
            state_of(&record, &live, unsupported, &url),
            State::LocalMissing | State::RemoteMissing | State::ServerChanged
        )
    }

    pub fn server(&self) -> ServerView {
        let me = self.inner.options.server.device_id();
        let (state, folders) = self.asked(LinkRemote::new(self.inner.options.server.clone()));
        let app_settings = self.inner.options.works.as_ref().map(|_| {
            let remote = LinkRemote::app_settings(self.inner.options.server.clone());
            let (state, folders) = self.asked(remote);
            AppSettingsServer {
                state,
                folder: folders.into_iter().find(|f| f.path == app_settings::PATH),
            }
        });
        ServerView {
            state,
            me,
            folders,
            app_settings,
        }
    }

    fn asked(&self, remote: LinkRemote) -> (&'static str, Vec<ServerFolder>) {
        if self.inner.options.server.url().is_empty() {
            return ("unset", Vec::new());
        }
        match remote.folders() {
            Ok(folders) => {
                self.hear(&folders);
                ("ok", folders.into_iter().map(ServerFolder::from).collect())
            }
            Err(_) if lock(&remote.heard).unsupported => ("unsupported", Vec::new()),
            Err(RemoteError::UpgradeRequired) => ("update_required", Vec::new()),
            Err(_) => ("offline", Vec::new()),
        }
    }

    /// Keeps what was heard of this device's folders for [`SyncHost::view`].
    fn hear(&self, folders: &[FolderInfo]) {
        let mut differs = false;
        for folder in self.inner.all() {
            if let Some(info) = folders.iter().find(|f| f.id == folder.id) {
                let mut heard = lock(&folder.remote.heard);
                if heard.folder.as_ref() != Some(info) {
                    heard.folder = Some(info.clone());
                    differs = true;
                }
            }
        }
        if differs {
            self.inner.changed();
        }
    }

    pub fn share_entries(&self, path: &str) -> Result<Vec<ShareEntry>, String> {
        LinkRemote::new(self.inner.options.server.clone())
            .share_entries(path)
            .map_err(|e| error_text(&e))
    }

    fn paths(&self) -> Vec<String> {
        self.inner
            .all()
            .iter()
            .filter(|f| !f.app_settings)
            .map(|f| lock(&f.record).path.clone())
            .collect()
    }

    fn check_root(&self, root: &str) -> Result<PathBuf, String> {
        const NO_FOLDER: &str = "フォルダがありません";
        if root.is_empty() {
            return Err(NO_FOLDER.into());
        }
        let root = std::path::absolute(root).map_err(|_| NO_FOLDER)?;
        let real = resolve_folder(&root).ok_or(NO_FOLDER)?;
        if real.parent().is_none() {
            return Err("ドライブ全体は同期できません".into());
        }
        let real_of = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let options = &self.inner.options;
        let holds_home = options
            .home
            .as_deref()
            .is_some_and(|home| real_of(home).starts_with(&real));
        let private = options.private.iter().any(|dir| {
            let dir = real_of(dir);
            real.starts_with(&dir) || dir.starts_with(&real)
        });
        if holds_home || private {
            return Err(REFUSED_FOLDER.into());
        }
        Ok(root)
    }

    fn server_folder(&self, remote: &LinkRemote, path: &str) -> Result<Option<FolderInfo>, String> {
        if names::check_path(path).is_err() {
            return Err("共有のフォルダ名に使えない文字があります".into());
        }
        if let Some(mine) = self.paths().iter().find(|mine| overlaps(mine, path)) {
            return Err(if mine == path {
                "追加済みです".into()
            } else {
                "他の同期フォルダと重なっています".into()
            });
        }
        let folders = remote.folders().map_err(|e| error_text(&e))?;
        if let Some(found) = folders.iter().find(|f| f.path == path) {
            return Ok(Some(found.clone()));
        }
        if folders.iter().any(|f| overlaps(&f.path, path)) {
            return Err("他の同期フォルダと重なっています".into());
        }
        Ok(None)
    }

    /// Sync folders are not nested. A folder which keeps the marker of the server folder being added is taken back
    /// (this device's list of folders was lost).
    fn check_place(&self, root: &Path, existing: Option<&str>) -> Result<(), String> {
        let synced: Vec<PathBuf> = self
            .inner
            .all()
            .iter()
            .map(|f| lock(&f.record).root.clone())
            .collect();
        match check_new_root(root, &synced) {
            Ok(()) => Ok(()),
            Err(AddError::Synchronised(at))
                if fs::canonicalize(root).is_ok_and(|real| real == at)
                    && existing.is_some_and(|id| Store::marker_is(root, id)) =>
            {
                Ok(())
            }
            Err(AddError::NotAFolder) => Err("フォルダがありません".into()),
            Err(AddError::WholeDisk) => Err("ドライブ全体は同期できません".into()),
            Err(AddError::Overlaps(_)) => Err("他の同期フォルダと重なっています".into()),
            Err(AddError::Synchronised(_)) => Err("同期中のフォルダです".into()),
        }
    }

    /// A folder which is not there is made only to hold a download: it may not be inside a
    /// synchronised folder.
    fn check_missing_place(&self, root: &Path) -> Result<(), String> {
        let real = resolve_folder(root).ok_or("フォルダがありません")?;
        let inside = self.inner.all().iter().any(|f| {
            let other = lock(&f.record).root.clone();
            real.starts_with(fs::canonicalize(&other).unwrap_or(other))
        });
        if inside {
            return Err("他の同期フォルダと重なっています".into());
        }
        let around = real.ancestors().find(|a| a.is_dir());
        match around.map(|a| check_new_root(a, &[])) {
            Some(Err(AddError::Synchronised(_))) => Err("同期中のフォルダです".into()),
            _ => Ok(()),
        }
    }

    /// [`Self::check_with`] for a folder which leaves nothing out of its own.
    #[cfg(test)]
    pub fn check(&self, root: &str, path: &str) -> Result<Check, String> {
        self.check_with(root, path, &Chosen::default())
    }

    /// Changes nothing, here or on the server.
    pub fn check_with(&self, root: &str, path: &str, chosen: &Chosen) -> Result<Check, String> {
        self.check_access()?;
        let root = self.check_root(root)?;
        let remote = LinkRemote::new(self.inner.options.server.clone());
        let existing = self.server_folder(&remote, path)?;
        let all = chosen.all.clone().unwrap_or_else(|| {
            let settings = existing.as_ref().map(|f| f.settings.clone());
            patterns(&settings.unwrap_or_default())
        });
        let excludes = excludes_of(&all, &chosen.here, &lock(&self.inner.names))?;
        let missing = !root.exists();
        if missing {
            self.check_missing_place(&root)?;
        } else {
            self.check_place(&root, existing.as_ref().map(|f| f.id.as_str()))?;
        }
        let mut listing = Listing::default();
        if !missing {
            listing.walk(&root);
        }
        if let Some(folder) = &existing {
            server_files(&remote, &folder.id, &mut listing)?;
        }
        let ((excluded, _), (kept, kept_bytes)) = listing.count(&excludes);
        let found = if missing {
            // Nothing is here yet: what the server has and is not left out is downloaded
            Preview {
                remote_files: kept,
                remote_bytes: kept_bytes,
                remote_only: kept,
                remote_only_bytes: kept_bytes,
                ..Preview::default()
            }
        } else {
            let id = existing.as_ref().map_or("new", |f| f.id.as_str());
            let mut config = self.inner.config(id, &root, false);
            config.ignore_here = chosen.here.clone();
            // With the list for all devices as it is going to be
            match &existing {
                Some(_) => preview_listed(&config, &remote, Some(&all)),
                None => preview_listed(&config, &NewFolder, Some(&all)),
            }
            .map_err(|e| engine_text(&e))?
        };
        // A folder of the share which is not registered is counted without registering it
        let (remote_known, remote_files, remote_bytes) = match &existing {
            Some(_) => (true, found.remote_files, found.remote_bytes),
            None => match remote.share_summary(path) {
                Ok(share) => (true, share.files, share.bytes),
                // A server which cannot count so
                Err(e) if is_unsupported(&e) || e == RemoteError::NotFound => (false, 0, 0),
                Err(e) => return Err(error_text(&e)),
            },
        };
        Ok(Check {
            exists: existing.is_some(),
            local_files: found.local_files,
            local_bytes: found.local_bytes,
            remote_known,
            remote_files,
            remote_bytes,
            different: found.different,
            different_paths: found.different_paths,
            local_only: found.local_only,
            remote_only: found.remote_only,
            local_only_bytes: found.local_only_bytes,
            remote_only_bytes: found.remote_only_bytes,
            unsyncable: found.unsyncable.len() as u64,
            excluded,
            id: existing.as_ref().map(|f| f.id.clone()),
            tools: detect::other_tools(&root, &detect::onedrive_folders()),
            policy: existing.map(|f| f.settings.conflict),
        })
    }

    /// [`Self::add_with`] for a folder which leaves nothing out of its own.
    #[cfg(test)]
    pub fn add(
        &self,
        root: &str,
        path: &str,
        if_empty: bool,
        choice: Option<JoinChoice>,
    ) -> Result<bool, String> {
        self.add_with(root, path, if_empty, choice, Chosen::default())
    }

    /// Adds a folder and starts synchronising it. `if_empty`: the folder of the share was not compared with this
    /// device's, which holds files. When the share's turns out to hold files too, nothing is added (false), so that
    /// the user sees first what would be replaced. `choice`: whose content is taken where the two differ.
    pub fn add_with(
        &self,
        root: &str,
        path: &str,
        if_empty: bool,
        choice: Option<JoinChoice>,
        chosen: Chosen,
    ) -> Result<bool, String> {
        // Refused before anything is registered
        excludes_of(
            chosen.all.as_deref().unwrap_or_default(),
            &chosen.here,
            &lock(&self.inner.names),
        )?;
        let _editing = lock(&self.inner.editing);
        if self.inner.unreadable.load(Ordering::SeqCst) {
            return Err(UNREADABLE.into());
        }
        // Another name was tried before this one
        self.inner.unregister(Some(path));
        self.check_access()?;
        let root = self.check_root(root)?;
        let remote = LinkRemote::new(self.inner.options.server.clone());
        let existing = self.server_folder(&remote, path)?;
        // The place offered for a download may not be there yet
        let made = !root.exists();
        if made {
            if existing.is_none() {
                return Err("フォルダがありません".into());
            }
            self.check_missing_place(&root)?;
            fs::create_dir_all(&root).map_err(|_| "フォルダを作成できません")?;
        }
        let added = self.add_at(
            &remote,
            root.clone(),
            path,
            existing,
            if_empty,
            choice,
            chosen,
        );
        if made && !matches!(added, Ok(true)) {
            // only what is empty is removed
            let _ = fs::remove_dir(root.join(names::MARKER_DIR));
            let _ = fs::remove_dir(&root);
        }
        added
    }

    #[allow(clippy::too_many_arguments)]
    fn add_at(
        &self,
        remote: &LinkRemote,
        root: PathBuf,
        path: &str,
        existing: Option<FolderInfo>,
        if_empty: bool,
        choice: Option<JoinChoice>,
        chosen: Chosen,
    ) -> Result<bool, String> {
        self.check_place(&root, existing.as_ref().map(|f| f.id.as_str()))?;
        let info = match existing {
            Some(info) => info,
            None => {
                let request = CreateFolder {
                    path: path.to_owned(),
                    settings: FolderSettings::default(),
                };
                let info = remote.create_folder(&request).map_err(|e| error_text(&e))?;
                lock(&self.inner.registered).push((info.id.clone(), path.to_owned()));
                info
            }
        };
        if if_empty && info.files > 0 {
            return Ok(false);
        }
        if !usable_id(&info.id) {
            return Err("サーバーのフォルダを使えません".into());
        }
        // The list for all devices is written first: the first cycle follows it
        let list = patterns(&info.settings);
        let info = match &chosen.all {
            Some(all) if *all != list => write_list(remote, &info, all, &list)?,
            _ => info,
        };
        self.inner.store.remove_state(&info.id)?;
        let record = Record {
            id: info.id.clone(),
            path: path.to_owned(),
            root: root.clone(),
            server: self.inner.options.server.url(),
            paused: false,
            removing: false,
            reverting: false,
            added_ms: now_ms(),
            last_synced_ms: None,
            ignore: chosen.here.clone(),
            unsettled: None,
        };
        let folder = self.inner.new_folder(record, false);
        let mut config = self.inner.config(&info.id, &root, false);
        config.ignore_here = chosen.here;
        let engine = Engine::add(config, folder.remote.clone())
            .and_then(|mut engine| {
                if let Some(choice) = choice {
                    engine.set_join_choice(choice)?;
                }
                Ok(engine)
            })
            .map_err(|e| {
                // Written before the rest was made: it must not keep the folder from being added again
                if Store::marker_is(&root, &info.id) {
                    let _ = fs::remove_file(root.join(names::MARKER_DIR).join("folder.json"));
                }
                engine_text(&e)
            })?;
        lock(&self.inner.folders).push(folder.clone());
        if let Err(e) = self.inner.save() {
            lock(&self.inner.folders).retain(|f| !Arc::ptr_eq(f, &folder));
            let _ = engine.remove();
            return Err(e);
        }
        lock(&self.inner.registered).retain(|(id, _)| *id != info.id);
        lock(&folder.remote.heard).folder = Some(info);
        let runner = self.inner.run(&folder, engine);
        *lock(&folder.runner) = Some(runner);
        self.inner.tick();
        self.inner.changed();
        Ok(true)
    }

    /// 「全デバイスで解除」: the folder is unregistered and this device stops; the files stay everywhere.
    /// The other devices stop when they hear of it.
    pub fn remove_all(&self, id: &str) -> Result<(), String> {
        let folder = self.folder(id)?;
        if folder.app_settings {
            return Err(FIXED.into());
        }
        match folder.remote.delete_folder(id) {
            Ok(()) | Err(RemoteError::FolderNotFound) => {}
            Err(e) => return Err(error_text(&e)),
        }
        match self.remove(id) {
            // the cycle which ran heard of it first
            Err(e) if !lock(&folder.record).removing => Err(e),
            _ => Ok(()),
        }
    }

    /// The folders which were removed for all devices and are not told yet.
    pub fn take_removed(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.inner.removed))
    }

    /// `preview`: only counts what would be put back.
    pub fn revert_change(
        &self,
        id: &str,
        change: &str,
        mode: RevertMode,
        path: Option<String>,
        preview: bool,
    ) -> Result<RevertResponse, String> {
        let folder = self.folder(id)?;
        let request = RevertRequest {
            mode,
            path,
            preview,
        };
        let response = folder
            .remote
            .revert_change(id, change, &request)
            .map_err(|e| error_text(&e))?;
        if !preview {
            // the entry is listed as reverted now
            if let Ok(folders) = folder.remote.folders() {
                self.hear(&folders);
            }
            self.sync_now(Some(id));
        }
        Ok(response)
    }

    /// `id`: a sync folder, also one which is not on this device; None: a new one. `chosen`: of a folder which is being
    /// added, what was chosen for it so far.
    pub fn excludes(
        &self,
        id: Option<&str>,
        chosen: Option<Chosen>,
    ) -> Result<ExcludeLists, String> {
        let local = id.and_then(|id| self.inner.find(id));
        // Not waited for, as it waits for the running cycle: the screen reads again once it is settled
        if let Some(folder) = &local {
            self.settle_later(folder);
        }
        let info = match id {
            None => None,
            Some(id) => {
                // Asked, as another device may have changed them; offline, what was heard last
                match LinkRemote::new(self.inner.options.server.clone()).folders() {
                    Ok(folders) => Some(
                        folders
                            .into_iter()
                            .find(|f| f.id == id)
                            .ok_or("フォルダが見つかりません")?,
                    ),
                    Err(e) => Some(
                        local
                            .as_ref()
                            .and_then(|f| lock(&f.remote.heard).folder.clone())
                            .ok_or_else(|| error_text(&e))?,
                    ),
                }
            }
        };
        let mut here = local
            .as_ref()
            .map_or_else(Vec::new, |f| lock(&f.record).ignore.clone());
        let mut all = info.as_ref().map_or_else(
            || patterns(&FolderSettings::default()),
            |i| patterns(&i.settings),
        );
        // Lines of `this:` written into the folder's list are no device's: shown as this one's, they would make
        // every save from the screen look stale
        all = tree::parted(&all).0;
        if let Some(chosen) = chosen {
            all = chosen.all.unwrap_or(all);
            here = chosen.here;
        }
        let defaults: Vec<String> = DEFAULT_EXCLUDES.iter().map(|l| (*l).to_owned()).collect();
        Ok(ExcludeLists {
            list: tree::joined(&all, &here),
            defaults: tree::joined(&defaults, &here),
            // once the list has conditions they are stopped already
            outdated: info
                .as_ref()
                .filter(|info| !exclude::has_conditions(&info.settings))
                .map_or_else(Vec::new, |info| self.inner.outdated(info)),
        })
    }

    /// The list of a folder being added, back in its two parts; `all` is None while it is as `base` had it.
    /// An error for a line which is not a pattern.
    pub fn parted(&self, list: &[String], base: &[String]) -> Result<Chosen, String> {
        let (all, here) = tree::parted(list);
        excludes_of(&all, &here, &lock(&self.inner.names))?;
        let all = (all != tree::parted(base).0).then_some(all);
        Ok(Chosen { all, here })
    }

    pub fn excluded(&self, id: &str) -> Result<Excluded, String> {
        let (all, here) = tree::parted(&self.excludes(Some(id), None)?.list);
        let excludes = excludes_of(&all, &here, &lock(&self.inner.names))?;
        let ((files, _), _) = self.listing(Some(id), None, true)?.count(&excludes);
        Ok(Excluded {
            files,
            names: tree::device_names(&all),
        })
    }

    /// Read again when `fresh`, or when those of another folder are kept.
    fn listing(
        &self,
        id: Option<&str>,
        root: Option<&str>,
        fresh: bool,
    ) -> Result<Arc<Listing>, String> {
        let key = format!("{id:?} {root:?}");
        let kept = lock(&self.inner.tree)
            .as_ref()
            .filter(|(of, _)| !fresh && *of == key)
            .map(|(_, listing)| listing.clone());
        if let Some(listing) = kept {
            return Ok(listing);
        }
        let mut listing = Listing::default();
        match id.and_then(|id| self.inner.find(id)) {
            Some(folder) => {
                let root = lock(&folder.record).root.clone();
                listing.walk(&root);
                // Offline, this device's files are chosen from
                if let Err(e) = server_files(folder.remote.as_ref(), &folder.id, &mut listing) {
                    crate::diag::info("sync", &format!("the server's files are not listed: {e}"));
                }
            }
            None => {
                if let Some(root) = root {
                    listing.walk(&self.check_root(root)?);
                }
                if let Some(id) = id {
                    let remote = LinkRemote::new(self.inner.options.server.clone());
                    server_files(&remote, id, &mut listing)?;
                }
            }
        }
        let listing = Arc::new(listing);
        *lock(&self.inner.tree) = Some((key, listing.clone()));
        Ok(listing)
    }

    /// `list`: as the screen has it, `base`: as it was shown. The folder's list and this device's own lines are kept
    /// apart ([`tree::parted`]); the folder's is written only when it changed, and not once the server has another one
    /// than `base`. Nothing is saved once this device's lines are others than `base` has.
    pub fn set_excludes(&self, id: &str, list: &[String], base: &[String]) -> Result<(), String> {
        let folder = self.folder(id)?;
        if folder.app_settings {
            return Err(FIXED.into());
        }
        let (all, here) = tree::parted(list);
        let (base, shown) = tree::parted(base);
        excludes_of(&all, &here, &lock(&self.inner.names))?;
        let _excluding = lock(&folder.excluding);
        // which lines there are to start from is not known before
        self.settle(&folder)?;
        let before = lock(&folder.record).ignore.clone();
        // Another save added or took away lines since these were shown: this one would undo that
        if shown != tree::parted(&tree::joined(&[], &before)).1 {
            return Err(HERE_CHANGED.into());
        }
        if all != base {
            let info = folder
                .remote
                .folders()
                .map_err(|e| error_text(&e))?
                .into_iter()
                .find(|f| f.id == id)
                .ok_or("フォルダが見つかりません")?;
            let save = Unsettled {
                base,
                all,
                before,
                here: here.clone(),
            };
            // Until both are written, what either state leaves out is left out: a line which moves from one
            // to the other is at no time in neither
            if save.here != save.before {
                // saved with the lines: Pinohub may end before the server answers
                lock(&folder.record).unsettled = Some(save.clone());
                self.keep_here(&folder, either(&save.before, &save.here))?;
            }
            match write_list(&folder.remote, &info, &save.all, &save.base) {
                Ok(_) => {}
                Err(WriteError::Refused(e)) => {
                    self.conclude(&folder, save.before)?;
                    return Err(e);
                }
                // The answer did not come: the server's list tells whether it is written
                Err(WriteError::Unknown(e)) => match shared_list(&folder) {
                    Some(now) if save.written(&now) => {}
                    Some(now) => {
                        self.conclude(&folder, save.lines(&now))?;
                        return Err(e);
                    }
                    // The lines stay as they are until [`Self::settle`] can ask
                    None => {
                        self.inner.changed();
                        self.sync_now(Some(id));
                        let kept = save.here != save.before;
                        return Err(if kept { UNCONFIRMED.into() } else { e });
                    }
                },
            }
        }
        let unsettled = lock(&folder.record).unsettled.take().is_some();
        if unsettled || lock(&folder.record).ignore != here {
            self.keep_here(&folder, here)?;
        }
        self.inner.changed();
        self.sync_now(Some(id));
        Ok(())
    }

    /// This device keeps `lines`, as it is known what became of a save.
    fn conclude(&self, folder: &Folder, lines: Vec<String>) -> Result<(), String> {
        lock(&folder.record).unsettled = None;
        self.keep_here(folder, lines)?;
        self.inner.changed();
        // Keeping other lines ends a running cycle, and the one which goes on may have ended with the former
        // ones: what those left out would wait for the next trigger
        self.sync_now(Some(&folder.id));
        Ok(())
    }

    /// A save whose end is not known is looked up: once the server's list can be read, this device keeps the lines
    /// which go with it. The caller holds the folder's `excluding`.
    fn settle(&self, folder: &Folder) -> Result<(), String> {
        let Some(save) = lock(&folder.record).unsettled.clone() else {
            return Ok(());
        };
        let now = shared_list(folder).ok_or(UNSETTLED)?;
        self.conclude(folder, save.lines(&now))
    }

    /// [`Self::settle`] on a thread of its own: it waits for the engine's, which may be the caller's.
    fn settle_later(&self, folder: &Arc<Folder>) {
        if lock(&folder.record).unsettled.is_none() {
            return;
        }
        let (host, folder) = (self.clone(), folder.clone());
        thread::spawn(move || {
            // a save which runs looks it up itself
            if let Ok(_excluding) = folder.excluding.try_lock() {
                if let Err(e) = host.settle(&folder) {
                    crate::diag::info("sync", &format!("a save stays unconfirmed: {e}"));
                }
            }
        });
    }

    /// What this device leaves out by itself becomes `lines`, for every cycle from the return on.
    fn keep_here(&self, folder: &Folder, lines: Vec<String>) -> Result<(), String> {
        lock(&folder.record).ignore.clone_from(&lines);
        self.inner.save()?;
        // the lock is not held while waiting: the engine's thread takes it too
        let applied = lock(&folder.runner).as_ref().map(|runner| {
            let (done, applied) = mpsc::channel();
            runner.interrupt_then(move |engine| {
                let _ = engine.set_ignore_here(lines);
                let _ = done.send(());
            });
            applied
        });
        if let Some(applied) = applied {
            // an end without a word: the folder is being removed
            let _ = applied.recv();
        }
        Ok(())
    }

    /// `open`: the levels to give besides the top. `id`: a sync folder, also one which is not on this device; `root`:
    /// the folder here of one which is being added. `fresh`: read again.
    #[allow(clippy::too_many_arguments)]
    pub fn tree(
        &self,
        id: Option<&str>,
        root: Option<&str>,
        list: &[String],
        selection: &str,
        open: &[String],
        fresh: bool,
    ) -> Result<TreeView, String> {
        let listing = self.listing(id, root, fresh)?;
        let lists = Lists { list };
        let selection = Selection::parse(selection).ok_or(BAD_PATTERN)?;
        let levels = std::iter::once("")
            .chain(open.iter().map(String::as_str))
            .map(|dir| {
                listing
                    .level(dir, &lists, &selection)
                    .map_err(|_| String::from(BAD_PATTERN))
            })
            .collect::<Result<_, _>>()?;
        Ok(TreeView {
            levels,
            conditions: tree::other_conditions(list),
            names: tree::device_names(list),
        })
    }

    /// The add screen was left, also after it added a folder: what it registered on the server and did not add is
    /// unregistered (files stay).
    pub fn cancel_add(&self) {
        let _editing = lock(&self.inner.editing);
        self.inner.unregister(None);
    }

    pub fn problems(&self, id: &str) -> Result<Vec<ProblemView>, String> {
        let folder = self.folder(id)?;
        let live = lock(&folder.live);
        Ok(live.problems.iter().map(ProblemView::from).collect())
    }

    pub fn conflicts(&self, id: &str) -> Result<Vec<ConflictSummary>, String> {
        let folder = self.folder(id)?;
        let conflicts = folder.remote.conflicts(id).map_err(|e| error_text(&e))?;
        lock(&folder.live).conflicts = conflicts.len() as u64;
        self.inner.changed();
        let me = self.inner.me();
        Ok(conflicts
            .into_iter()
            .map(|c| ConflictSummary {
                who: who(&c.author, &me),
                id: c.id,
                path: c.path,
                at_ms: c.at_ms,
            })
            .collect())
    }

    fn side(&self, folder: &Folder, content: &Content, author: &Author) -> Side {
        let text = (content.size <= TEXT_LIMIT)
            .then(|| {
                let mut bytes = Capped::new(TEXT_LIMIT);
                folder
                    .remote
                    .download(&folder.id, &content.hash, &mut bytes)
                    .ok()?;
                as_text(bytes.bytes)
            })
            .flatten();
        Side {
            who: who(author, &self.inner.me()),
            time_ms: content.edited_ms.unwrap_or(content.modified_ms),
            size: content.size,
            text,
        }
    }

    pub fn conflict(&self, id: &str, conflict: &str) -> Result<ConflictDetail, String> {
        let folder = self.folder(id)?;
        let found = folder
            .remote
            .conflicts(id)
            .map_err(|e| error_text(&e))?
            .into_iter()
            .find(|c| c.id == conflict)
            .ok_or("この競合は解決済みです")?;
        let current = found.current.as_ref().filter(|e| e.is_live());
        Ok(ConflictDetail {
            kept: self.side(&folder, &found.content, &found.author),
            current: current
                .filter(|e| e.kind == EntryKind::File)
                .and_then(|e| Some(self.side(&folder, e.content.as_ref()?, &e.author))),
            current_version: current.map(|e| e.version.clone()),
            id: found.id,
            path: found.path,
        })
    }

    pub fn resolve(
        &self,
        id: &str,
        conflict: &str,
        choice: Choice,
        current_version: Option<String>,
    ) -> Result<(), String> {
        let folder = self.folder(id)?;
        let request = ResolveRequest {
            choice,
            current_version,
        };
        folder
            .remote
            .resolve(id, conflict, &request)
            .map_err(|e| error_text(&e))?;
        {
            let mut live = lock(&folder.live);
            live.conflicts = live.conflicts.saturating_sub(1);
        }
        self.inner.changed();
        self.sync_now(Some(id));
        Ok(())
    }

    fn change_view(&self, change: Change) -> ChangeView {
        ChangeView {
            who: who(&change.author, &self.inner.me()),
            id: change.id,
            kind: change.kind,
            at_ms: change.at_ms,
            counts: change.counts,
            path: change.path,
            files: change.files,
            target_ms: change.target_ms,
            gap_after: change.gap_after,
        }
    }

    /// Last changed first. Also has what changed before the server kept a history, and what is in the versions only.
    pub fn listed_files(&self, id: &str) -> Result<Vec<ListedFile>, String> {
        let folder = self.folder(id)?;
        let mut files = Vec::new();
        let mut since = 0;
        loop {
            let query = ChangesQuery {
                since,
                ..ChangesQuery::default()
            };
            let response = folder
                .remote
                .changes(id, &query)
                .map_err(|e| error_text(&e))?;
            files.extend(
                response
                    .changes
                    .into_iter()
                    .filter(|e| matches!(e.kind, EntryKind::File | EntryKind::Deleted)),
            );
            if !response.more || response.next <= since {
                break;
            }
            since = response.next;
        }
        // A deleted folder is not a file: leave out the deletions which others are under
        let parents: HashSet<String> = files
            .iter()
            .flat_map(|e| {
                e.path
                    .match_indices('/')
                    .map(|(at, _)| e.path[..at].to_owned())
            })
            .collect();
        files.retain(|e| e.is_live() || !parents.contains(&e.path));
        // All of them: a file which is not listed cannot have its versions brought back
        files.sort_by_key(|e| std::cmp::Reverse((e.at_ms, e.seq)));
        let me = self.inner.me();
        Ok(files
            .into_iter()
            .map(|e| ListedFile {
                who: who(&e.author, &me),
                deleted: !e.is_live(),
                path: e.path,
                at_ms: e.at_ms,
            })
            .collect())
    }

    /// `before`: the `next` of the page of the newer ones.
    pub fn changes(&self, id: &str, before: Option<&str>) -> Result<ChangePage, String> {
        let folder = self.folder(id)?;
        let page = folder
            .remote
            .history(id, before)
            .map_err(|e| error_text(&e))?;
        Ok(ChangePage {
            changes: page
                .changes
                .into_iter()
                .map(|c| self.change_view(c))
                .collect(),
            next: page.next,
        })
    }

    /// `after`: the `next` of the page before.
    pub fn change(
        &self,
        id: &str,
        change: &str,
        after: Option<&str>,
    ) -> Result<ChangeFiles, String> {
        let folder = self.folder(id)?;
        let detail = folder
            .remote
            .change(id, change, after)
            .map_err(|e| error_text(&e))?;
        Ok(ChangeFiles {
            change: self.change_view(detail.change),
            files: detail.files,
            next: detail.next,
        })
    }

    pub fn compare(
        &self,
        id: &str,
        path: &str,
        before: Option<SideRef>,
        after: Option<SideRef>,
    ) -> Result<Compare, String> {
        let folder = self.folder(id)?;
        let image = image_type(path);
        let limit = if image.is_some() {
            IMAGE_LIMIT
        } else {
            TEXT_LIMIT
        };
        let sides = [before, after];
        if sides.iter().flatten().any(|side| side.size > limit) {
            return Ok(Compare::Other);
        }
        let fetch = |side: SideRef| -> Result<Vec<u8>, String> {
            let mut bytes = Capped::new(limit);
            folder
                .remote
                .download(id, &side.hash, &mut bytes)
                .map_err(|e| error_text(&e))?;
            Ok(bytes.bytes)
        };
        let [before, after] = sides.map(|side| side.map(fetch).transpose());
        let (before, after) = (before?, after?);
        if let Some(kind) = image {
            let url = |bytes: Vec<u8>| {
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                format!("data:{kind};base64,{data}")
            };
            return Ok(Compare::Image {
                before: before.map(url),
                after: after.map(url),
            });
        }
        let readable = |side: Option<Vec<u8>>| match side {
            None => Some(None),
            Some(bytes) => as_text(bytes).map(Some),
        };
        Ok(match (readable(before), readable(after)) {
            (Some(before), Some(after)) => Compare::Text { before, after },
            _ => Compare::Other,
        })
    }

    /// `before`: the `next` of the page of the newer ones.
    pub fn versions(&self, id: &str, path: &str, before: Option<&str>) -> Result<Versions, String> {
        let folder = self.folder(id)?;
        let page = folder
            .remote
            .versions_page(id, path, before)
            .map_err(|e| error_text(&e))?;
        let me = self.inner.me();
        let versions = page
            .versions
            .into_iter()
            .map(|v| VersionView {
                who: who(&v.author, &me),
                size: v.content.map(|c| c.size),
                version: v.version,
                at_ms: v.at_ms,
                current: v.current,
            })
            .collect();
        Ok(Versions {
            versions,
            next: page.next,
        })
    }

    /// The files of the large change shown with `token`; none for a change of the share itself, of which the server
    /// tells the numbers only.
    pub fn affected(&self, id: &str, token: &str) -> Result<Vec<Affected>, String> {
        let folder = self.folder(id)?;
        let token = token.to_owned();
        let paths = self
            .ask(&folder, move |engine| engine.pending_paths(&token))?
            .map_err(|e| engine_text(&e))?;
        Ok(paths
            .into_iter()
            .map(|p| Affected {
                path: p.path,
                deleted: p.deleted,
            })
            .collect())
    }

    /// `current_version`: that of the current file as it was shown.
    pub fn restore(
        &self,
        id: &str,
        path: &str,
        version: &str,
        current_version: Option<String>,
    ) -> Result<(), String> {
        let folder = self.folder(id)?;
        let request = RestoreRequest {
            path: path.to_owned(),
            version: version.to_owned(),
            current_version,
        };
        folder
            .remote
            .restore(id, &request)
            .map_err(|e| error_text(&e))?;
        self.sync_now(Some(id));
        Ok(())
    }

    /// Stops the cycles and waits, up to `wait`, for the running ones to end at their next file: before Pinohub ends.
    /// The engines are safe to kill at any point; this only lets a file which is being replaced be put in place.
    pub fn quiesce(&self, wait: Duration) {
        let (done, finished) = mpsc::channel();
        let mut waiting = 0;
        for folder in self.inner.all() {
            if let Some(runner) = &*lock(&folder.runner) {
                runner.set_triggers(Triggers::default());
                // Asked until `resume`: `interrupt_then` would start another cycle right after
                if !folder.quiesced.swap(true, Ordering::SeqCst) {
                    lock(&folder.interrupt).request();
                }
                let done = done.clone();
                runner.run(move |_| {
                    let _ = done.send(());
                });
                waiting += 1;
            }
        }
        let until = Instant::now() + wait;
        for _ in 0..waiting {
            let left = until.saturating_duration_since(Instant::now());
            if finished.recv_timeout(left).is_err() {
                break;
            }
        }
    }

    /// After [`SyncHost::quiesce`], when Pinohub did not end after all.
    pub fn resume(&self) {
        for folder in self.inner.all() {
            if folder.quiesced.swap(false, Ordering::SeqCst) {
                lock(&folder.interrupt).withdraw();
            }
            let paused = lock(&folder.record).paused;
            if let Some(runner) = &*lock(&folder.runner) {
                runner.set_triggers(triggers_of(self.inner.options.triggers, paused));
                if !paused {
                    runner.sync_now();
                }
            }
        }
    }

    /// Pinohub ends: waits shortly, and leaves what still runs to end with the process (dropping a `Runner` would wait
    /// for its whole cycle).
    pub fn shutdown(&self) {
        self.quiesce(Duration::from_secs(5));
        for folder in self.inner.all() {
            if let Some(runner) = lock(&folder.runner).take() {
                std::mem::forget(runner);
            }
        }
    }

    /// Whether the running cycle of a folder was asked to end.
    #[cfg(test)]
    pub(crate) fn interrupting(&self, id: &str) -> bool {
        self.inner
            .find(id)
            .is_some_and(|folder| lock(&folder.interrupt).is_requested())
    }

    #[cfg(test)]
    pub(crate) fn stop(&self) {
        for folder in self.inner.all() {
            let runner = lock(&folder.runner).take();
            drop(runner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_is_told_from_the_list_which_the_server_has() {
        let list = |lines: &[&str]| lines.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        let save = Unsettled {
            base: list(&["/a/", "/moved/"]),
            all: list(&["/a/", "/new/"]),
            before: list(&["/own/"]),
            here: list(&["/moved/"]),
        };
        // as it was written, and with what another device did after it
        assert_eq!(save.lines(&save.all), save.here);
        assert_eq!(save.lines(&list(&["/a/", "/new/", "/other/"])), save.here);
        assert_eq!(save.lines(&save.base), save.before);
        // neither: another device changed the list
        let both = list(&["/own/", "/moved/"]);
        assert_eq!(save.lines(&list(&["/a/", "/moved/", "/other/"])), both);
        assert_eq!(save.lines(&list(&["/a/"])), both);
        let reordered = Unsettled {
            all: list(&["/moved/", "/a/"]),
            ..save
        };
        assert_eq!(reordered.lines(&list(&["/b/"])), both);
    }

    #[test]
    fn the_last_sync_is_of_a_complete_cycle() {
        let mut record = Record {
            id: "f".into(),
            path: "notes".into(),
            root: "/r".into(),
            server: "http://s".into(),
            paused: false,
            removing: false,
            reverting: false,
            added_ms: 0,
            last_synced_ms: None,
            ignore: Vec::new(),
            unsettled: None,
        };
        // A cycle which left something: what fails every time does not look synchronised
        assert!(!note_cycle(&mut record, false, "http://s", 1_000_000));
        assert_eq!(record.last_synced_ms, None);
        assert!(note_cycle(&mut record, true, "http://s", 2_000_000));
        assert_eq!(record.last_synced_ms, Some(2_000_000));
        // Not saved again within a minute, but for another address of the server
        assert!(!note_cycle(&mut record, true, "http://s", 2_030_000));
        assert!(note_cycle(&mut record, false, "http://t", 2_040_000));
        assert_eq!(
            (record.server.as_str(), record.last_synced_ms),
            ("http://t", Some(2_000_000))
        );
    }

    #[test]
    fn a_long_gap_between_ticks_is_a_sleep() {
        assert!(!slept(TICK));
        assert!(!slept(TICK + SLEPT));
        assert!(slept(TICK + SLEPT + Duration::from_secs(1)));
    }
}
