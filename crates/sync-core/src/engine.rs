//! A cycle: check the folder and its marker, receive the server's changes, let names which differ
//! by case only follow the server's, finish an "undo" which was asked for, read the local folder,
//! compare the three states, stop if the folder would be emptied, send, then change local files,
//! and record each path only after its files are done. A cycle can stop anywhere; the next one
//! starts from what is on disk and comes to the same result.

mod journal;
mod mass;
mod renames;
mod undo;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pinohub_sync_protocol::api::{
    ChangesQuery, Choice, CommitRequest, DeviceReport, NewContent, Op, OpResult, PendingAction,
    PendingRequest, ResolveRequest,
};
use pinohub_sync_protocol::exclude::{patterns, Device, ExcludeError, Excludes, Platform};
use pinohub_sync_protocol::path as names;
use pinohub_sync_protocol::{
    hash, rules, Author, Conflict, ConflictPolicy, Content, Entry, EntryKind, FolderInfo,
    FolderState, MassCounts, Version, Via,
};
use serde::{Deserialize, Serialize};

use self::mass::{destructive, Key};
use crate::permissions;
use crate::app_settings::{self, Apps};
use crate::apply::{DirRemoval, Local, Refused};
use crate::db::{BaseEntry, Db, DbError, Intent};
use crate::fsutil::{self, join_rel};
use crate::marker::{self, MarkerState};
use crate::plan::{self, base_of, Action, FilePermissions, Plan};
use crate::remote::{Remote, RemoteError};
use crate::scan::{self, Found, Problem, ProblemKind, Scan};
use crate::transfer::{Parts, Sink, While};
use crate::{Observer, Step};

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub folder_id: String,
    pub root: PathBuf,
    /// Outside the folder.
    pub state_db: PathBuf,
    pub device: String,
    /// Its name on the tailnet (the MagicDNS short name); None: not known yet.
    pub tailnet_name: Option<String>,
    pub platform: Platform,
    /// Files modified more recently than this are left for later.
    pub quiet: Duration,
    /// Free space to leave on the disk besides the file being received.
    pub reserve_bytes: u64,
    /// The storage keeps the execute permission. Android's does not (the shared storage shows none, a card all of
    /// them): a file keeps the value it has on the server there.
    pub permissions: bool,
    pub trash_keep: Duration,
    /// Gitignore syntax, besides the folder's list for all devices. See [`Engine::set_ignore_here`].
    pub ignore_here: Vec<String>,
    /// Asked before the folder is read, before each change and while a content is sent or received: what holds the
    /// cycles back now.
    pub gate: Gate,
    /// The folder's storage can be taken out (Android's cards): no file of it is held open while the server is
    /// waited for, and the reading of a large one ends once the storage goes ([`Hold::Absent`]).
    pub removable: bool,
    /// Android's media store names the files here. It renames a file which is being written to
    /// `.pending-<digits>-NAME`: while that is there, NAME is not taken as deleted.
    pub media_store: bool,
    /// The folder is the apps' common folder, synchronised as 「アプリの設定」: only what
    /// [`pinohub_sync_protocol::app_settings`] lists, of the apps which are ready for it here.
    pub app_settings: bool,
    /// Used with `app_settings` only.
    pub apps: Apps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// The system does not let the app see every file (Android without its access to all files):
    /// what is hidden must not be taken as deleted.
    NoAccess,
    Waiting,
    /// The storage of the folder is not there, or is being taken out: nothing of it is opened.
    Absent,
}

/// The default holds nothing back.
#[derive(Clone, Default)]
pub struct Gate(Option<Arc<dyn Fn() -> Option<Hold> + Send + Sync>>);

impl Gate {
    pub fn new(ask: impl Fn() -> Option<Hold> + Send + Sync + 'static) -> Self {
        Gate(Some(Arc::new(ask)))
    }

    pub fn held(&self) -> Option<Hold> {
        self.0.as_ref().and_then(|ask| ask())
    }
}

impl fmt::Debug for Gate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Gate")
    }
}

/// What Android's media store names a file which is being written or which was moved to its bin:
/// neither is a file of the folder.
const MEDIA_STORE_EXCLUDES: &[&str] = &[".pending-*", ".trashed-*"];

fn left_out_here(config: &EngineConfig) -> Vec<&str> {
    let platform = if config.media_store {
        MEDIA_STORE_EXCLUDES
    } else {
        &[]
    };
    platform
        .iter()
        .copied()
        .chain(config.ignore_here.iter().map(String::as_str))
        .collect()
}

/// `list`: the folder's list where it is about to be written; None: as the folder has it.
fn exclusions(
    config: &EngineConfig,
    folder: &FolderInfo,
    list: Option<&[String]>,
) -> Result<(Excludes, Excludes), ExcludeError> {
    if config.app_settings {
        let fixed = app_settings::excludes(&config.apps, &config.root, &folder.apps);
        return Ok((fixed.clone(), fixed));
    }
    let settings = &folder.settings;
    let list = list.map_or_else(|| patterns(settings), <[String]>::to_vec);
    let all = Excludes::new(&list)?;
    let device = Device {
        platform: config.platform,
        name: config.tailnet_name.clone(),
    };
    let here = all
        .clone()
        .and_conditions(&list, &device)?
        .and_here(&left_out_here(config))?;
    Ok((all, here))
}

impl EngineConfig {
    pub fn new(
        folder_id: impl Into<String>,
        root: impl Into<PathBuf>,
        state_db: impl Into<PathBuf>,
        device: impl Into<String>,
    ) -> Self {
        Self {
            folder_id: folder_id.into(),
            root: root.into(),
            state_db: state_db.into(),
            device: device.into(),
            tailnet_name: None,
            platform: Platform::current(),
            quiet: Duration::from_secs(3),
            reserve_bytes: 1 << 30,
            permissions: !cfg!(target_os = "android"),
            trash_keep: Duration::from_secs(7 * 24 * 60 * 60),
            ignore_here: Vec::new(),
            gate: Gate::default(),
            removable: false,
            media_store: cfg!(target_os = "android"),
            app_settings: false,
            apps: Apps::default(),
        }
    }
}

/// What it replaces is kept in the server's history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinChoice {
    Download,
    Upload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Direction {
    Outgoing,
    Incoming,
    /// The server saw it on the share and waits itself.
    Share,
}

/// A running cycle ends at the next file boundary. While it is asked for, every cycle ends there.
#[derive(Debug, Clone, Default)]
pub struct Interrupt(Arc<AtomicUsize>);

impl Interrupt {
    pub fn request(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    /// Takes one [`Interrupt::request`] back.
    pub fn withdraw(&self) {
        let mut now = self.0.load(Ordering::SeqCst);
        while now > 0 {
            match self
                .0
                .compare_exchange(now, now - 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return,
                Err(other) => now = other,
            }
        }
    }

    pub fn is_requested(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffectedPath {
    pub path: String,
    /// The change removes it; otherwise it replaces its content.
    pub deleted: bool,
}

/// A change which waits for [`Engine::approve`] ("apply") or [`Engine::revert`] ("undo"): one
/// which would leave the folder empty, or what an earlier state of the server would replace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MassChange {
    pub direction: Direction,
    pub counts: MassCounts,
    /// Names exactly this change.
    pub token: String,
    /// The server is in an earlier state than this device has seen: however small the change is,
    /// it is asked about.
    #[serde(default)]
    pub rolled_back: bool,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    change: MassChange,
    keys: BTreeSet<Key>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    UpToDate,
    /// Changes are left for the next cycle.
    Syncing,
    Interrupted,
    Paused,
    NeedsConfirm(MassChange),
    /// The server cannot be reached, or its storage is away.
    Offline(String),
    /// The local folder or its marker is not there. Nothing is taken as deleted.
    FolderMissing,
    RemoteFolderMissing,
    /// Not enough space, here or on the server.
    DiskFull,
    /// The server speaks another version of the protocol, or is in a state which this version does
    /// not know. Nothing is synchronised until one of the two is updated.
    UpgradeRequired,
    /// The host's [`Gate`] is closed. Nothing is read, sent or changed, and nothing is taken as
    /// deleted.
    Held(Hold),
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub status: Status,
    pub uploaded: u32,
    pub downloaded: u32,
    pub deleted_local: u32,
    pub deleted_remote: u32,
    /// Folders made or removed, here or on the server.
    pub folders: u32,
    pub new_conflicts: u32,
    /// Open conflicts of the folder when the cycle began.
    pub conflicts: u64,
    /// Paths left for a later cycle.
    pub pending: u32,
    pub problems: Vec<Problem>,
    /// A large file was transferred and others wait for their turn, one a cycle: the next cycle runs at once.
    pub at_once: bool,
}

impl SyncReport {
    pub fn changed(&self) -> bool {
        self.uploaded
            + self.downloaded
            + self.deleted_local
            + self.deleted_remote
            + self.folders
            + self.new_conflicts
            > 0
    }
}

#[derive(Debug)]
pub enum EngineError {
    Io(io::Error),
    Db(String),
    Config(String),
    Remote(RemoteError),
    /// The large change is no longer the one which was shown.
    Stale,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Io(e) => write!(f, "file error: {e}"),
            EngineError::Db(e) => write!(f, "state database error: {e}"),
            EngineError::Config(e) => f.write_str(e),
            EngineError::Remote(e) => write!(f, "{e}"),
            EngineError::Stale => f.write_str("the change to confirm is no longer current"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<io::Error> for EngineError {
    fn from(e: io::Error) -> Self {
        EngineError::Io(e)
    }
}

impl From<DbError> for EngineError {
    fn from(e: DbError) -> Self {
        EngineError::Db(e.0)
    }
}

impl From<RemoteError> for EngineError {
    fn from(e: RemoteError) -> Self {
        EngineError::Remote(e)
    }
}

enum Stop {
    Status(Status),
    Error(EngineError),
}

impl From<RemoteError> for Stop {
    fn from(e: RemoteError) -> Self {
        Stop::Status(match e {
            RemoteError::Offline(e) | RemoteError::Unavailable(e) => Status::Offline(e),
            RemoteError::FolderNotFound | RemoteError::FolderMissing => Status::RemoteFolderMissing,
            RemoteError::InsufficientStorage => Status::DiskFull,
            RemoteError::UpgradeRequired => Status::UpgradeRequired,
            other => Status::Failed(other.to_string()),
        })
    }
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        if fsutil::is_disk_full(&e) {
            Stop::Status(Status::DiskFull)
        } else {
            Stop::Error(e.into())
        }
    }
}

impl From<DbError> for Stop {
    fn from(e: DbError) -> Self {
        // SQLite's message for a full disk
        if e.0.contains("disk is full") {
            Stop::Status(Status::DiskFull)
        } else {
            Stop::Error(e.into())
        }
    }
}

struct Wanted {
    path: String,
    entry: Entry,
    expected: Option<String>,
    /// The permissions of the file it replaces.
    local: Option<FilePermissions>,
}

/// Remembers why writing a download failed.
struct Recording<W> {
    into: W,
    disk_full: bool,
}

impl<W> Recording<W> {
    fn note<T>(&mut self, done: io::Result<T>) -> io::Result<T> {
        if let Err(e) = &done {
            self.disk_full |= fsutil::is_disk_full(e);
        }
        done
    }
}

impl<W: Write> Write for Recording<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.into.write(bytes);
        self.note(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        let flushed = self.into.flush();
        self.note(flushed)
    }
}

struct ServerSide {
    folder: FolderInfo,
    excludes: Excludes,
    entries: BTreeMap<String, Entry>,
    /// The paths whose entries cannot be used: nothing is done with them.
    unusable: BTreeSet<String>,
    left_out: LeftOut,
}

type ServerView = (BTreeMap<String, Entry>, BTreeSet<String>, LeftOut);

#[derive(Default)]
struct LeftOut {
    /// The live paths: a folder which holds one is not deleted on the server from here.
    paths: BTreeSet<String>,
    /// The files which only this device leaves out: the sync folder is not empty with them.
    files: u64,
    live_files: Vec<String>,
}

struct Look {
    base: BTreeMap<String, BaseEntry>,
    scan: Scan,
    plan: Plan,
    /// The files taken back in which are based on nothing of the server's.
    unbased: BTreeSet<String>,
}

fn within(path: &str, set: &BTreeSet<String>) -> bool {
    set.contains(path) || names::ancestors(path).any(|dir| set.contains(dir))
}

pub struct Engine {
    config: EngineConfig,
    remote: Arc<dyn Remote>,
    db: Db,
    observer: Option<Observer>,
    trash_cleaned: Option<Instant>,
    interrupt: Interrupt,
    listed: Arc<Mutex<Option<Excludes>>>,
    /// Whether this cycle reads, sets and sends permissions.
    keeps_permissions: bool,
}

fn absolute(config: &mut EngineConfig) -> Result<(), EngineError> {
    config.root = std::path::absolute(&config.root)?;
    config.state_db = std::path::absolute(&config.state_db)?;
    // The apps' common folder holds this device's state too, in a part which is not synchronised
    let never_sent = |inside: &Path| {
        let parts: Vec<_> = inside.iter().map(|part| part.to_string_lossy()).collect();
        config.app_settings
            && Excludes::app_settings::<&str>(&[]).is_excluded(&parts.join("/"), false)
    };
    if config
        .state_db
        .strip_prefix(&config.root)
        .is_ok_and(|inside| !never_sent(inside))
        && !config.state_db.starts_with(marker::dir(&config.root))
    {
        return Err(EngineError::Config(
            "the state database must not be in the synchronised folder".into(),
        ));
    }
    Ok(())
}

impl Engine {
    /// Writes the folder's marker. Fails on the folder of another sync.
    pub fn add(mut config: EngineConfig, remote: Arc<dyn Remote>) -> Result<Self, EngineError> {
        absolute(&mut config)?;
        if !config.root.is_dir() {
            return Err(EngineError::Config("not a folder".into()));
        }
        marker::write(&config.root, &config.folder_id).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                EngineError::Config("the folder belongs to another sync folder".into())
            } else {
                e.into()
            }
        })?;
        Self::open(config, remote)
    }

    /// A missing folder is reported by each cycle, not here.
    pub fn open(mut config: EngineConfig, remote: Arc<dyn Remote>) -> Result<Self, EngineError> {
        absolute(&mut config)?;
        let db = Db::open(&config.state_db, &config.folder_id)?;
        Ok(Self {
            config,
            remote,
            db,
            observer: None,
            trash_cleaned: None,
            interrupt: Interrupt::default(),
            listed: Arc::default(),
            keeps_permissions: false,
        })
    }

    /// What the last cycle left out here, kept up to date; None before the first. For [`crate::Runner`]'s watcher.
    pub(crate) fn listed(&self) -> Arc<Mutex<Option<Excludes>>> {
        self.listed.clone()
    }

    pub fn interrupt_handle(&self) -> Interrupt {
        self.interrupt.clone()
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    #[doc(hidden)]
    pub fn set_observer(&mut self, observer: Observer) {
        self.observer = Some(observer);
    }

    pub fn set_paused(&mut self, paused: bool) -> Result<(), EngineError> {
        if paused {
            self.db.set_meta("paused", "1")?;
        } else {
            self.db.remove_meta("paused")?;
        }
        Ok(())
    }

    pub fn is_paused(&self) -> Result<bool, EngineError> {
        Ok(self.db.meta("paused")?.is_some())
    }

    /// To be called before the first cycle. Without a choice the shared content stays, and this
    /// device's is kept as a conflict (under "latest", in the history).
    pub fn set_join_choice(&mut self, choice: JoinChoice) -> Result<(), EngineError> {
        if self.db.meta("joined")?.is_none() {
            self.db.set_meta_json("join_choice", &choice)?;
        }
        Ok(())
    }

    /// Leaving out is not deleting: what is left out stays here and on the server, and nothing is
    /// remembered of it, so that taking it back in deletes nothing either.
    pub fn set_ignore_here(&mut self, lines: Vec<String>) -> Result<(), EngineError> {
        Excludes::new::<&str>(&[])
            .and_then(|list| list.and_here(&lines))
            .map_err(|e| EngineError::Config(e.to_string()))?;
        self.config.ignore_here = lines;
        Ok(())
    }

    pub fn set_device_names(&mut self, device: String, tailnet_name: Option<String>) {
        self.config.device = device;
        self.config.tailnet_name = tailnet_name;
    }

    pub fn pending_confirmation(&self) -> Result<Option<MassChange>, EngineError> {
        Ok(self.db.meta_json::<Pending>("pending")?.map(|p| p.change))
    }

    pub fn undo_waits(&self) -> Result<bool, EngineError> {
        Ok(self.undo_left()?)
    }

    /// Sorted. Empty for a change on the share ([`Direction::Share`]), of which the server tells
    /// only the numbers.
    pub fn pending_paths(&self, token: &str) -> Result<Vec<AffectedPath>, EngineError> {
        let mut paths: Vec<AffectedPath> = self
            .take_pending(token)?
            .keys
            .into_iter()
            .map(|key| AffectedPath {
                path: key.path,
                deleted: key.deleted,
            })
            .collect();
        paths.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(paths)
    }

    /// Call [`Engine::sync_once`] next.
    pub fn approve(&mut self, token: &str) -> Result<(), EngineError> {
        let pending = self.take_pending(token)?;
        if pending.change.direction == Direction::Share {
            self.remote.pending(
                &self.config.folder_id,
                &PendingRequest {
                    action: PendingAction::Apply,
                    token: token.to_owned(),
                },
            )?;
        } else {
            let mut approved = self.approved()?;
            approved.extend(pending.keys);
            self.db.set_meta_json("approved", &approved)?;
        }
        self.db.remove_meta("pending")?;
        Ok(())
    }

    fn take_pending(&self, token: &str) -> Result<Pending, EngineError> {
        self.db
            .meta_json::<Pending>("pending")?
            .filter(|p| p.change.token == token)
            .ok_or(EngineError::Stale)
    }

    fn approved(&self) -> Result<BTreeSet<Key>, DbError> {
        Ok(self.db.meta_json("approved")?.unwrap_or_default())
    }

    /// What keeps the cycle from running is in the report's status.
    pub fn sync_once(&mut self) -> Result<SyncReport, EngineError> {
        let mut report = SyncReport::default();
        match self.cycle(&mut report) {
            Ok(()) if report.pending > 0 => report.status = Status::Syncing,
            Ok(()) => report.status = Status::UpToDate,
            Err(Stop::Status(status)) => report.status = status,
            Err(Stop::Error(e)) => return Err(e),
        }
        if !matches!(
            report.status,
            Status::Offline(_)
                | Status::RemoteFolderMissing
                | Status::UpgradeRequired
                | Status::Held(_)
        ) {
            self.tell_server(false, report.status == Status::Paused);
        }
        Ok(report)
    }

    pub fn conflicts(&self) -> Result<Vec<Conflict>, EngineError> {
        Ok(self.remote.conflicts(&self.config.folder_id)?)
    }

    /// `current_version`: that of the conflict's current content as it was shown.
    pub fn resolve_conflict(
        &mut self,
        conflict: &str,
        choice: Choice,
        current_version: Option<String>,
    ) -> Result<(), EngineError> {
        let request = ResolveRequest {
            choice,
            current_version,
        };
        Ok(self
            .remote
            .resolve(&self.config.folder_id, conflict, &request)?)
    }

    /// The folder's files stay, here and on the server.
    pub fn remove(self) -> Result<(), EngineError> {
        if self.config.gate.held() != Some(Hold::Absent)
            && marker::check(&self.config.root, &self.config.folder_id) == MarkerState::Ok
        {
            // without seeing every file, what was set aside stays where it is
            if self.config.gate.held() != Some(Hold::NoAccess) {
                self.local().recover(&mut Vec::new())?;
            }
            marker::remove(&self.config.root)?;
        }
        // It goes off the server's list of devices. One which is not reached keeps it for now.
        let _ = self.remote.leave_folder(&self.config.folder_id);
        let db = self.config.state_db.clone();
        drop(self);
        for suffix in ["", "-wal", "-shm"] {
            let mut name = db.clone().into_os_string();
            name.push(suffix);
            match fs::remove_file(name) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn local(&self) -> Local<'_> {
        Local {
            root: &self.config.root,
            device: &self.config.device,
            observer: self.observer.as_ref(),
            gate: self.config.removable.then_some(&self.config.gate),
        }
    }

    fn not_held(&self) -> impl Fn() -> bool + Send + 'static {
        let gate = self.config.gate.clone();
        move || gate.held().is_none()
    }

    fn present(&self) -> impl Fn() -> bool + Send + 'static {
        let gate = self.config.removable.then(|| self.config.gate.clone());
        move || {
            gate.as_ref()
                .is_none_or(|gate| gate.held() != Some(Hold::Absent))
        }
    }

    fn step(&self, step: Step<'_>) {
        if let Some(observer) = &self.observer {
            observer(step);
        }
    }

    /// To be called where one file is done and the next is not started.
    fn check_interrupt(&self) -> Result<(), Stop> {
        if self.interrupt.is_requested() {
            Err(Stop::Status(Status::Interrupted))
        } else {
            Ok(())
        }
    }

    fn check_folder(&self) -> Result<(), Stop> {
        match self.config.gate.held() {
            // the same as a folder which is not found: it is where the storage was
            Some(Hold::Absent) => return Err(Stop::Status(Status::FolderMissing)),
            Some(hold) => return Err(Stop::Status(Status::Held(hold))),
            None => {}
        }
        match marker::check(&self.config.root, &self.config.folder_id) {
            MarkerState::Ok => Ok(()),
            MarkerState::Missing | MarkerState::Other => Err(Stop::Status(Status::FolderMissing)),
        }
    }

    fn cycle(&mut self, report: &mut SyncReport) -> Result<(), Stop> {
        if self.db.meta("paused")?.is_some() {
            return Err(Stop::Status(Status::Paused));
        }
        self.check_interrupt()?;
        self.check_folder()?;
        self.local().recover(&mut report.problems)?;
        // Asked each time, as another storage may be at the folder now. The apps' settings keep
        // their permissions on each device.
        self.keeps_permissions = self.config.permissions
            && !self.config.app_settings
            && fsutil::keeps_permissions(&marker::dir(&self.config.root).join("tmp"));
        let mut server = self.receive_server(&mut report.problems)?;
        report.conflicts = server.folder.conflicts;
        if self.config.app_settings {
            // A folder of Kakiume which was made anew is compared as on a device which joins: nothing which is missing
            // or new in it is a change made here.
            if !app_settings::handed_over(&self.config.root)? {
                self.db.forget_below("kakiume")?;
            }
            // before anything of Kakiume arrives or leaves
            app_settings::hand_over(&self.config.apps, &self.config.root, &server.folder.apps)?;
        }
        self.forget_excluded(&server)?;
        self.sync_journals(&server, report)?;
        self.adopt_intents(&server.entries)?;
        let mut held = self.follow_renames(&server.entries, &mut report.problems)?;
        if self.undo_left()? {
            held.extend(self.finish_undo(&server, report)?);
            // it changed the server
            server = self.receive_server(&mut Vec::new())?;
        }
        // Until one cycle is complete, nothing says what this device's files are based on.
        let joining = self.db.meta("joined")?.is_none();
        let mut look = self.look(&server)?;
        if look
            .plan
            .actions
            .iter()
            .any(|a| matches!(a, Action::DeleteRemote { .. }))
        {
            // A second reading, so that a move which happened during the first one is not sent as
            // a deletion.
            look = self.look(&server)?;
        }
        self.step(Step::Scanned);
        self.check_folder()?;
        // Kakiume's folder was removed while it was read: the next cycle sees it anew.
        if self.config.app_settings
            && !server.excludes.is_excluded("kakiume", true)
            && !app_settings::handed_over(&self.config.root)?
        {
            report.pending += 1;
            report.at_once = true;
            return Ok(());
        }
        look.plan
            .actions
            .retain(|a| !within(a.path(), &held) && !within(a.path(), &server.unusable));
        report.pending += look.scan.pending + held.len() as u32;
        report.problems.append(&mut look.scan.problems.clone());
        report.problems.append(&mut look.plan.problems);
        let allow_mass = self.check_mass(&look, &server, joining)?;
        self.db.remove_meta("pending")?;
        let transfers = look
            .plan
            .actions
            .iter()
            .any(|a| !matches!(a, Action::Adopt { .. } | Action::Forget { .. }));
        if transfers {
            self.tell_server(true, false);
        }
        self.execute(look, &server, joining, allow_mass, report)?;
        self.db.remove_meta("approved")?;
        if report.pending == 0 {
            self.db.set_meta("joined", "1")?;
            self.db.remove_meta("rolled_back")?;
            self.db.remove_meta("join_choice")?;
            // everything up to here is in the folder
            self.db.set_meta_json("applied", &self.db.cursor()?)?;
        }
        if self
            .trash_cleaned
            .is_none_or(|at| at.elapsed() > Duration::from_secs(3600))
        {
            self.local().clean_trash(self.config.trash_keep);
            self.trash_cleaned = Some(Instant::now());
        }
        Ok(())
    }

    /// A server which does not hear it, or is older and has no place for it, changes nothing.
    fn tell_server(&self, syncing: bool, paused: bool) {
        let applied = self.db.meta_json::<u64>("applied");
        let report = DeviceReport {
            name: self.config.device.clone(),
            mobile: cfg!(target_os = "android"),
            seq: applied.ok().flatten().unwrap_or_default(),
            syncing,
            paused,
        };
        let _ = self.remote.report_device(&self.config.folder_id, &report);
    }

    fn receive_server(&mut self, problems: &mut Vec<Problem>) -> Result<ServerSide, Stop> {
        let folder = self.pull()?;
        match &folder.status {
            FolderState::Ok => {}
            FolderState::Missing => return Err(Stop::Status(Status::RemoteFolderMissing)),
            FolderState::Unknown => return Err(Stop::Status(Status::UpgradeRequired)),
            FolderState::NeedsConfirm { counts, token } => {
                let change = MassChange {
                    direction: Direction::Share,
                    counts: *counts,
                    token: token.clone(),
                    rolled_back: false,
                };
                self.db.set_meta_json(
                    "pending",
                    &Pending {
                        change: change.clone(),
                        keys: BTreeSet::new(),
                    },
                )?;
                return Err(Stop::Status(Status::NeedsConfirm(change)));
            }
        }
        let failed = |e: ExcludeError| Stop::Status(Status::Failed(e.to_string()));
        let (all, excludes) = exclusions(&self.config, &folder, None).map_err(failed)?;
        *self.listed.lock().unwrap_or_else(PoisonError::into_inner) = Some(excludes.clone());
        let (entries, unusable, left_out) = self.server_view(&all, &excludes, problems)?;
        Ok(ServerSide {
            folder,
            excludes,
            entries,
            unusable,
            left_out,
        })
    }

    fn pull(&mut self) -> Result<FolderInfo, Stop> {
        let mut restarted = false;
        loop {
            let since = self.db.cursor()?;
            let head = self.db.head()?;
            let query = ChangesQuery {
                since,
                head_seq: head.as_ref().map(|h| h.seq),
                head_nonce: head.map(|h| h.nonce),
            };
            let response = self.remote.changes(&self.config.folder_id, &query)?;
            if response.reset {
                if restarted {
                    let message = "the server does not keep its position".to_owned();
                    return Err(Stop::Status(Status::Failed(message)));
                }
                restarted = true;
                // The server's history is not the one seen before: join both sides anew, and
                // replace nothing here unasked.
                self.db.forget_server()?;
                continue;
            }
            if response.more && response.next <= since {
                let message = "the server's change list does not advance".to_owned();
                return Err(Stop::Status(Status::Failed(message)));
            }
            self.db.apply_changes(&response.changes, response.next)?;
            if !response.more {
                self.db.set_head(&response.head)?;
                self.step(Step::Pulled);
                return Ok(response.folder);
            }
        }
    }

    /// `all`: what the folder leaves out on all devices; `excludes`: with this one's.
    fn server_view(
        &self,
        all: &Excludes,
        excludes: &Excludes,
        problems: &mut Vec<Problem>,
    ) -> Result<ServerView, Stop> {
        let mut entries = self.db.remote_all()?;
        let mut unusable = BTreeSet::new();
        let mut left_out = LeftOut::default();
        entries.retain(|path, entry| {
            let usable = names::check_path(path).is_ok()
                && match entry.kind {
                    EntryKind::File => entry
                        .content
                        .as_ref()
                        .is_some_and(|c| hash::is_hash(&c.hash)),
                    EntryKind::Dir | EntryKind::Deleted => true,
                    EntryKind::Unknown => false,
                };
            if !usable {
                problems.push(Problem {
                    path: path.clone(),
                    kind: ProblemKind::BadServerEntry,
                });
                unusable.insert(path.clone());
            }
            let is_dir = entry.kind == EntryKind::Dir;
            let excluded = excludes.is_excluded(path, is_dir);
            if excluded && entry.is_live() {
                left_out.paths.insert(path.clone());
                if entry.kind == EntryKind::File {
                    left_out.live_files.push(path.clone());
                    left_out.files += u64::from(!all.is_excluded(path, false));
                }
            }
            usable && !excluded
        });
        Ok((entries, unusable, left_out))
    }

    /// An excluded path is no longer followed; that is not a deletion. What both sides had of a
    /// file is kept aside for when it is taken back in ([`Engine::take_back`]).
    fn forget_excluded(&self, server: &ServerSide) -> Result<(), DbError> {
        self.db.batch(|db| {
            for (path, base) in db.base_all()? {
                if server.excludes.is_excluded(&path, base.dir) {
                    // An app which was reset makes its settings anew: what was here before says nothing
                    // about that file, so the server's stays.
                    let reset =
                        self.config.app_settings && !join_rel(&self.config.root, &path).exists();
                    if !base.dir && !reset {
                        db.set_excluded(&path, &base)?;
                    }
                    db.remove_base(&path)?;
                }
            }
            for path in &server.left_out.live_files {
                db.add_excluded(path)?;
            }
            Ok(())
        })
    }

    /// The files which were left out and are not any more. One which is here and on the server is
    /// compared from what both had when it was left out: a content which did not change here takes
    /// the server's, and never replaces it. Returns those without such a record: what is here of
    /// them is based on nothing of the server's.
    fn take_back(
        &self,
        server: &ServerSide,
        scan: &Scan,
        base: &mut BTreeMap<String, BaseEntry>,
    ) -> Result<BTreeSet<String>, DbError> {
        let mut unbased = BTreeSet::new();
        self.db.batch(|db| {
            for (path, had) in db.excluded()? {
                if !base.contains_key(&path) {
                    if server.excludes.is_excluded(&path, false) || scan.is_unknown(&path) {
                        continue;
                    }
                    let here = matches!(scan.files.get(&path), Some(Found::File { .. }));
                    let entry = server.entries.get(&path);
                    if here && entry.is_some_and(|e| e.kind == EntryKind::File) {
                        match had {
                            Some(had) => {
                                db.set_base(&path, &had)?;
                                base.insert(path.clone(), had);
                            }
                            // kept until a record says that the two sides agree
                            None => {
                                unbased.insert(path);
                                continue;
                            }
                        }
                    }
                }
                db.remove_excluded(&path)?;
            }
            Ok(())
        })?;
        Ok(unbased)
    }

    /// A content sent in a cycle which did not learn the result, and which the server has from
    /// this device, is what both sides last had: later edits of the file build on it.
    fn adopt_intents(&self, server: &BTreeMap<String, Entry>) -> Result<(), Stop> {
        let intents = self.db.intents()?;
        if intents.is_empty() {
            return Ok(());
        }
        let base = self.db.base_all()?;
        for Intent { path, hash, seen } in intents {
            // as it was when it was sent: it never arrived
            let Some(entry) = server
                .get(&path)
                .filter(|e| seen.as_ref() != Some(&e.version))
            else {
                continue;
            };
            let known = base.get(&path);
            // Another device may have made the same content: only what this one wrote counts (by its id: two
            // devices may go by the same name, and one may be renamed). A record without an id, as a server of
            // before the ids gives it, is told by the name.
            let me = self.remote.device_id();
            let ours = |author: &Author, content: &Option<Content>| {
                let mine = if author.device_id.is_empty() {
                    author.device == self.config.device
                } else {
                    author.device_id == me
                };
                author.via == Via::Device
                    && mine
                    && content.as_ref().is_some_and(|c| c.hash == hash)
            };
            if ours(&entry.author, &entry.content) {
                if known.is_none_or(|b| b.version != entry.version) {
                    let mut base = base_of(entry);
                    // of a new file: what was sent, so that a change made since is seen
                    let sent = entry.content.as_ref().and_then(|c| c.mode);
                    base.mode = known.and_then(|b| b.mode).or(sent);
                    self.record(&path, base)?;
                }
                continue;
            }
            // Something else came after it: then it is in the history, unless it never arrived.
            let earlier = self
                .remote
                .versions(&self.config.folder_id, &path)?
                .into_iter()
                .take_while(|v| seen.as_ref() != Some(&v.version))
                .find(|v| ours(&v.author, &v.content));
            if let Some(Version {
                version,
                content: Some(content),
                ..
            }) = earlier
            {
                let base = BaseEntry {
                    dir: false,
                    hash: content.hash,
                    executable: content.executable,
                    mode: known.and_then(|b| b.mode).or(content.mode),
                    version,
                    synced_ms: 0,
                };
                self.record(&path, base)?;
            }
        }
        self.db.clear_intents()?;
        Ok(())
    }

    fn record(&self, path: &str, mut base: BaseEntry) -> Result<(), DbError> {
        base.synced_ms = fsutil::now_ms();
        self.db.set_base(path, &base)
    }

    fn look(&self, server: &ServerSide) -> Result<Look, Stop> {
        let mut base = self.db.base_all()?;
        let live = server.entries.iter().filter(|(_, e)| e.is_live());
        let preferred: BTreeSet<String> =
            base.keys().chain(live.map(|(p, _)| p)).cloned().collect();
        let cache = self.db.cache_all()?;
        let scan = scan::scan(&scan::Options {
            root: &self.config.root,
            excludes: &server.excludes,
            quiet: self.config.quiet,
            permissions: self.keeps_permissions,
            preferred: &preferred,
            cache: &cache,
            interrupt: &self.interrupt,
            present: &self.present(),
            media_store: self.config.media_store,
        });
        // a reading which was cut short says nothing about what is not there
        self.check_interrupt()?;
        let mut scan = scan.map_err(|_| Stop::Status(Status::FolderMissing))?;
        if self.config.app_settings {
            app_settings::check_files(&self.config.root, &mut scan);
        }
        self.db.save_cache(&cache, &scan.cache)?;
        let mut kept = self.db.kept()?;
        for path in kept.clone() {
            if !scan.files.contains_key(&path) && !scan.is_unknown(&path) {
                self.db.remove_kept(&path)?;
                kept.remove(&path);
            }
        }
        let unbased = self.take_back(server, &scan, &mut base)?;
        let plan = plan::plan(&base, &scan, &server.entries, &kept, &server.left_out.paths);
        Ok(Look {
            base,
            scan,
            plan,
            unbased,
        })
    }

    fn execute(
        &mut self,
        look: Look,
        server: &ServerSide,
        joining: bool,
        allow_mass: bool,
        report: &mut SyncReport,
    ) -> Result<(), Stop> {
        self.db.batch(|db| {
            for action in &look.plan.actions {
                match action {
                    Action::Adopt { path, base } => {
                        self.record(path, base.clone())?;
                        if base.dir {
                            db.remove_kept(path)?;
                        }
                    }
                    Action::Forget { path } => db.remove_base(path)?,
                    _ => {}
                }
            }
            Ok(())
        })?;
        let shown = self.set_permissions(&look, report)?;
        let mut wanted = Vec::new();
        self.send(
            &look,
            server,
            &shown,
            joining,
            allow_mass,
            report,
            &mut wanted,
        )?;
        self.change_local(&look, &server.excludes, wanted, report)
    }

    /// The changes of permissions alone, before anything is sent. Returns what each file shows
    /// after it, which may not be what was asked for: the content is synchronised either way, and
    /// it is not tried again until the server has something new.
    fn set_permissions(
        &self,
        look: &Look,
        report: &mut SyncReport,
    ) -> Result<BTreeMap<String, u32>, Stop> {
        let mut shown = BTreeMap::new();
        for action in &look.plan.actions {
            let Action::Chmod {
                path,
                mode,
                local,
                record,
            } = action
            else {
                continue;
            };
            self.check_interrupt()?;
            self.check_folder()?;
            let now = match self.local().set_mode(path, *mode) {
                Ok(Some(now)) => now,
                Ok(None) => {
                    report.pending += 1;
                    continue;
                }
                Err(e) => {
                    self.refused(path, e, report)?;
                    continue;
                }
            };
            shown.insert(path.clone(), now);
            if let Some((entry, content)) = record
                .as_ref()
                .and_then(|e| e.content.as_ref().map(|c| (e, c)))
            {
                let mut base = base_of(entry);
                base.mode = Some(permissions::agreed(now, *mode, local.mine, content));
                self.record(path, base)?;
            }
        }
        Ok(shown)
    }

    #[allow(clippy::too_many_arguments)]
    fn send(
        &mut self,
        look: &Look,
        server: &ServerSide,
        shown: &BTreeMap<String, u32>,
        joining: bool,
        allow_mass: bool,
        report: &mut SyncReport,
        wanted: &mut Vec<Wanted>,
    ) -> Result<(), Stop> {
        let folder = self.config.folder_id.clone();
        let mut puts = Vec::new();
        for action in &look.plan.actions {
            let Action::Put {
                path,
                base,
                permissions,
            } = action
            else {
                continue;
            };
            let Some(Found::File {
                hash,
                size,
                modified_ms,
                ..
            }) = look.scan.files.get(path)
            else {
                continue;
            };
            let known = look.base.get(path).filter(|b| !b.dir);
            puts.push((
                path,
                base,
                hash,
                *size,
                *permissions,
                *modified_ms,
                known.map(|b| b.synced_ms),
            ));
        }
        // Of the large files of their own, one a cycle: what changes meanwhile does not wait for all of them.
        let (mut large, mut waiting) = (false, 0);
        puts.retain(|p| {
            let next = !self.is_large(p.0) || !large;
            large |= self.is_large(p.0);
            waiting += u32::from(!next);
            next
        });
        report.pending += waiting;
        let failed = self.upload(
            puts.iter().map(|p| (p.0.as_str(), p.2.as_str(), p.3)),
            report,
        )?;
        puts.retain(|p| !failed.contains(p.2.as_str()));
        report.at_once |= waiting > 0 && puts.iter().any(|p| self.is_large(p.0));

        self.check_interrupt()?;
        let mut ops = Vec::new();
        let mut folders = Vec::new();
        for action in &look.plan.actions {
            if let Action::DeleteRemote { path, base, dir } = action {
                let op = Op::Delete {
                    path: path.clone(),
                    base: base.clone(),
                };
                if *dir {
                    folders.push(op);
                } else {
                    ops.push(op);
                }
            }
        }
        // the deepest first, so that each is empty when its turn comes
        folders.sort_by_key(|op| std::cmp::Reverse(names::depth(op.path())));
        ops.append(&mut folders);
        let mut new_folders: Vec<&str> = look
            .plan
            .actions
            .iter()
            .filter(|a| matches!(a, Action::MakeRemoteDir { .. }))
            .map(Action::path)
            .collect();
        new_folders.sort_by_key(|p| names::depth(p));
        ops.extend(new_folders.into_iter().map(|path| Op::Mkdir {
            path: path.to_owned(),
        }));
        let now = fsutil::now_ms();
        let latest = server.folder.settings.conflict == ConflictPolicy::Latest;
        let choice = match joining {
            true => self.db.meta_json::<JoinChoice>("join_choice")?,
            false => None,
        };
        for (path, base, hash, size, permissions, modified_ms, synced_ms) in &puts {
            let content = NewContent {
                hash: (*hash).clone(),
                size: *size,
                executable: permissions.executable,
                mode: permissions.mode,
                modified_ms: *modified_ms,
                edit_age_ms: rules::edit_age(*modified_ms, *synced_ms, look.scan.started_ms, now),
            };
            let path = (*path).clone();
            let other = server
                .entries
                .get(&path)
                .filter(|e| e.content.as_ref().is_some_and(|c| c.hash != content.hash));
            // An app's settings file which is based on nothing is often the one it has just made, and Kakiume's
            // files a copy of older ones: the server's stays also after joining.
            let settings = self.config.app_settings
                && pinohub_sync_protocol::app_settings::keeps_theirs(&path);
            // But a list of words which is based on nothing is joined with the server's, whatever was chosen for
            // the rest: neither side loses a word.
            let joined = self.config.app_settings
                && base.is_none()
                && pinohub_sync_protocol::app_settings::is_merged(&path);
            let unbased = (joining || settings) && base.is_none() && other.is_some();
            // A joining device does not know what its content is based on, and an old copy may
            // have a new time: the current content stays and this one goes into the history,
            // when a person chose so, or under "latest" without a choice. Chosen the other way,
            // this one takes the place of the current one, which the history keeps.
            let keep_theirs =
                choice == Some(JoinChoice::Download) || (choice.is_none() && (latest || settings));
            // The same for a file taken back in after it was left out.
            let returned = latest && base.is_none() && other.is_some();
            let keep_theirs =
                !joined && ((unbased && keep_theirs) || (returned && look.unbased.contains(&path)));
            ops.push(if keep_theirs {
                Op::Archive { path, content }
            } else {
                let base = match other {
                    Some(other) if unbased && !joined && choice == Some(JoinChoice::Upload) => {
                        Some(other.version.clone())
                    }
                    _ => (*base).clone(),
                };
                Op::Put {
                    path,
                    base,
                    content,
                }
            });
        }
        if ops.is_empty() {
            return Ok(());
        }
        let intents: Vec<Intent> = puts
            .iter()
            .map(|p| Intent {
                path: p.0.clone(),
                hash: p.2.clone(),
                seen: server.entries.get(p.0).map(|e| e.version.clone()),
            })
            .collect();
        self.db.set_intents(&intents)?;
        self.step(Step::Committing);
        let request = CommitRequest {
            device: self.config.device.clone(),
            ops,
            allow_mass_change: allow_mass,
        };
        let response = self.remote.commit(&folder, &request)?;
        self.step(Step::Committed);
        if let Some(counts) = response.refused {
            // The server may count as deletions what is seen as moves here.
            let keys = destructive(Direction::Outgoing, look, server, joining).all;
            let change = MassChange {
                direction: Direction::Outgoing,
                counts,
                token: String::new(),
                rolled_back: false,
            };
            return Err(self.wait_for_person(change, keys)?);
        }
        if response.results.len() != request.ops.len() {
            let message = "the server answered another number of operations".to_owned();
            return Err(Stop::Status(Status::Failed(message)));
        }
        // One transaction: a first synchronisation has thousands of results.
        self.db.batch(|db| {
            for (op, result) in request.ops.iter().zip(response.results) {
                self.step(Step::Recording(op.path()));
                self.sent(op, result, look, server, shown, report, wanted)?;
            }
            db.set_head(&response.head)?;
            db.clear_intents()
        })?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn sent(
        &self,
        op: &Op,
        result: OpResult,
        look: &Look,
        server: &ServerSide,
        shown: &BTreeMap<String, u32>,
        report: &mut SyncReport,
        wanted: &mut Vec<Wanted>,
    ) -> Result<(), DbError> {
        // what the file here shows now; None where no permissions are kept
        let mode_of = |path: &str| {
            let scanned = match look.scan.files.get(path) {
                Some(Found::File { mode, .. }) => *mode,
                _ => None,
            };
            shown.get(path).copied().or(scanned)
        };
        let local = |path: &str, base: Option<&BaseEntry>| {
            mode_of(path).map(|mode| FilePermissions {
                mode,
                mine: permissions::changed_here(mode, base),
            })
        };
        match (op, result) {
            (Op::Put { path, content, .. }, OpResult::Applied { entry }) => {
                let mut mode = mode_of(path);
                let mut executable = content.executable;
                // The server merged a change which came in between: the file takes it.
                let other = entry.content.as_ref().filter(|c| {
                    c.executable != content.executable || c.mode != content.mode
                });
                if let (Some(now), Some(server)) = (mode, other) {
                    let target = permissions::target(now, 0, server);
                    if let Ok(Some(set)) = self.local().set_mode(path, target) {
                        mode = Some(permissions::agreed(set, target, 0, server));
                    }
                    executable = server.executable;
                }
                self.record(
                    path,
                    BaseEntry {
                        dir: false,
                        hash: content.hash.clone(),
                        executable,
                        mode,
                        version: entry.version,
                        synced_ms: 0,
                    },
                )?;
                report.uploaded += 1;
            }
            // The server has the lines of both. Later changes here are based on what was sent, until this device has
            // the merged one.
            (Op::Put { path, content, .. }, OpResult::Merged { current, kept }) => {
                let mode = mode_of(path);
                self.record(
                    path,
                    BaseEntry {
                        dir: false,
                        hash: content.hash.clone(),
                        executable: content.executable,
                        mode,
                        version: kept,
                        synced_ms: 0,
                    },
                )?;
                report.uploaded += 1;
                let usable = current.kind == EntryKind::File
                    && current
                        .content
                        .as_ref()
                        .is_some_and(|c| hash::is_hash(&c.hash));
                if usable {
                    wanted.push(Wanted {
                        path: path.clone(),
                        entry: current,
                        expected: Some(content.hash.clone()),
                        // where the lines changed nothing there, its permissions did not either
                        local: local(path, look.base.get(path)),
                    });
                } else {
                    report.pending += 1;
                }
            }
            // The server kept this content; this device takes the current one.
            (
                Op::Put { path, content, .. },
                result @ (OpResult::Conflict { .. } | OpResult::Superseded { .. }),
            ) => {
                if matches!(result, OpResult::Conflict { .. }) {
                    report.new_conflicts += 1;
                }
                let (OpResult::Conflict { current, .. } | OpResult::Superseded { current }) =
                    result
                else {
                    return Ok(());
                };
                let usable = current.kind == EntryKind::File
                    && current
                        .content
                        .as_ref()
                        .is_some_and(|c| hash::is_hash(&c.hash));
                if usable {
                    wanted.push(Wanted {
                        path: path.clone(),
                        entry: current,
                        expected: Some(content.hash.clone()),
                        // what was changed here is laid over the current one, and sent next
                        local: local(path, look.base.get(path)),
                    });
                } else {
                    report.pending += 1;
                }
            }
            // The current content stays (see `send`): this device takes it.
            (Op::Archive { path, content }, OpResult::Archived) => {
                if let Some(current) = server.entries.get(path) {
                    wanted.push(Wanted {
                        path: path.clone(),
                        entry: current.clone(),
                        expected: Some(content.hash.clone()),
                        local: local(path, look.base.get(path)),
                    });
                }
            }
            (Op::Mkdir { path }, OpResult::Applied { entry }) if entry.kind == EntryKind::Dir => {
                self.record(path, base_of(&entry))?;
                self.db.remove_kept(path)?;
                report.folders += 1;
            }
            (Op::Delete { path, .. }, OpResult::Applied { .. }) => {
                match look.base.get(path) {
                    Some(base) if base.dir => report.folders += 1,
                    Some(_) => report.deleted_remote += 1,
                    None => {}
                }
                self.db.remove_base(path)?;
            }
            (op, OpResult::Rejected { code, message }) => report.problems.push(Problem {
                path: op.path().to_owned(),
                kind: ProblemKind::Rejected(format!("{code}: {message}")),
            }),
            // nothing happened there: shown with its reason, and tried again
            (op, OpResult::Failed { reason, .. }) => {
                report.problems.push(Problem {
                    path: op.path().to_owned(),
                    kind: ProblemKind::Server(reason),
                });
                report.pending += 1;
            }
            // It changed on the server meanwhile: the next cycle sees how.
            _ => report.pending += 1,
        }
        Ok(())
    }

    /// Returns the contents which could not be sent.
    fn upload<'a>(
        &self,
        files: impl Iterator<Item = (&'a str, &'a str, u64)>,
        report: &mut SyncReport,
    ) -> Result<BTreeSet<String>, Stop> {
        let mut by_hash = BTreeMap::new();
        for (path, hash, size) in files {
            by_hash.entry(hash.to_owned()).or_insert((path, size));
        }
        let mut failed = BTreeSet::new();
        if by_hash.is_empty() {
            return Ok(failed);
        }
        let hashes: Vec<String> = by_hash.keys().cloned().collect();
        let folder = &self.config.folder_id;
        for hash in self.remote.missing_content(folder, &hashes)? {
            let Some(&(path, size)) = by_hash.get(&hash) else {
                continue;
            };
            self.check_interrupt()?;
            self.check_folder()?;
            self.step(Step::Uploading(path));
            let opened = self.local().target(path).ok().and_then(|full| {
                let file = File::open(&full).ok()?;
                // a folder can be opened on Linux, but not read
                let is_file = file.metadata().is_ok_and(|m| m.is_file());
                is_file.then_some((full, file))
            });
            let sent = match opened {
                Some((full, file)) => {
                    let content: Box<dyn Read + Send> = if self.config.removable {
                        drop(file);
                        Box::new(Parts::new(full))
                    } else {
                        Box::new(file)
                    };
                    let content = While::new(content.take(size), self.not_held());
                    self.remote.upload(folder, &hash, size, Box::new(content))
                }
                None => Err(RemoteError::HashMismatch),
            };
            if sent.is_err() {
                // the sending may have been ended because the folder is held back now
                self.check_folder()?;
            }
            match sent {
                Ok(()) => {}
                // The file changed while it was read: the next cycle reads it again.
                Err(RemoteError::HashMismatch) => {
                    self.db.forget_cached(path)?;
                    report.pending += 1;
                    failed.insert(hash);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(failed)
    }

    /// Changes the local folder: deletions first, then renames, folders and files. The marker is
    /// checked before each change, so that nothing is made where the folder was.
    fn change_local(
        &mut self,
        look: &Look,
        excludes: &Excludes,
        mut wanted: Vec<Wanted>,
        report: &mut SyncReport,
    ) -> Result<(), Stop> {
        // where each content can be copied from, instead of being received again
        let mut sources: HashMap<String, PathBuf> = look
            .scan
            .files
            .iter()
            .filter_map(|(path, found)| match found {
                Found::File { hash, .. } => Some((hash.clone(), join_rel(&self.config.root, path))),
                Found::Dir => None,
            })
            .collect();
        let mut remove_dirs = Vec::new();
        let mut set_aside = Vec::new();
        let mut make_dirs = Vec::new();
        for action in &look.plan.actions {
            match action {
                Action::DeleteLocalFile { path, hash } => {
                    self.check_interrupt()?;
                    self.check_folder()?;
                    // before the file goes: see `receive`
                    self.db.forget_cached(path)?;
                    match self.local().remove_file(path, hash) {
                        Ok(Some(trashed)) => {
                            self.db.remove_base(path)?;
                            report.deleted_local += 1;
                            sources.insert(hash.clone(), trashed);
                        }
                        Ok(None) => report.pending += 1,
                        Err(e) => self.refused(path, e, report)?,
                    }
                }
                Action::DeleteLocalDir { path } => remove_dirs.push(path),
                Action::SetAside { path } => set_aside.push(path),
                Action::MakeLocalDir { path, entry } => make_dirs.push((path, entry)),
                Action::Download {
                    path,
                    entry,
                    expected,
                    local,
                } => wanted.push(Wanted {
                    path: path.clone(),
                    entry: entry.clone(),
                    expected: expected.clone(),
                    local: *local,
                }),
                _ => {}
            }
        }
        remove_dirs.sort_by_key(|p| std::cmp::Reverse(names::depth(p)));
        for path in remove_dirs {
            self.check_interrupt()?;
            self.check_folder()?;
            match self.local().remove_dir(path, excludes) {
                Ok(removal) => {
                    self.db.remove_base(path)?;
                    if removal == DirRemoval::KeptExcluded {
                        self.db.add_kept(path)?;
                    } else {
                        self.db.remove_kept(path)?;
                    }
                    if removal == DirRemoval::Removed {
                        report.folders += 1;
                    }
                    // With other content left, it is made again on the server next time.
                    if removal == DirRemoval::KeptContent {
                        report.pending += 1;
                    }
                }
                Err(e) => self.refused(path, e, report)?,
            }
        }
        for path in set_aside {
            self.check_interrupt()?;
            self.check_folder()?;
            // first the records: without them the old paths are never taken as deleted
            self.db.remove_base_tree(path)?;
            match self.local().set_aside(path) {
                Ok(()) => report.pending += 1,
                Err(e) => self.refused(path, e, report)?,
            }
        }
        make_dirs.sort_by_key(|(path, _)| names::depth(path));
        for (path, entry) in make_dirs {
            self.check_interrupt()?;
            self.check_folder()?;
            match self.local().make_dir(path) {
                Ok(true) => {
                    self.record(path, base_of(entry))?;
                    self.db.remove_kept(path)?;
                    report.folders += 1;
                }
                Ok(false) => report.pending += 1,
                Err(e) => self.refused(path, e, report)?,
            }
        }
        // the large ones after the others, and one of them a cycle
        wanted.sort_by_key(|file| self.is_large(&file.path));
        let mut large = false;
        for file in wanted {
            if large && self.is_large(&file.path) {
                report.pending += 1;
                report.at_once = true;
                continue;
            }
            self.check_interrupt()?;
            let received = self.receive(&file, &mut sources, report)?;
            large |= received && self.is_large(&file.path);
        }
        Ok(())
    }

    fn is_large(&self, path: &str) -> bool {
        self.config.app_settings && pinohub_sync_protocol::app_settings::is_bulk(path)
    }

    fn refused(&self, path: &str, e: Refused, report: &mut SyncReport) -> Result<(), Stop> {
        let kind = match e {
            Refused::Blocked(kind) => kind,
            Refused::Io(e) if fsutil::is_disk_full(&e) => {
                return Err(Stop::Status(Status::DiskFull))
            }
            // In use by another program, or not permitted: tried again in the next cycle.
            Refused::Io(e) => {
                report.pending += 1;
                ProblemKind::Failed(e.to_string())
            }
        };
        report.problems.push(Problem {
            path: path.to_owned(),
            kind,
        });
        Ok(())
    }

    /// False: the file was not moved into place.
    fn receive(
        &self,
        wanted: &Wanted,
        sources: &mut HashMap<String, PathBuf>,
        report: &mut SyncReport,
    ) -> Result<bool, Stop> {
        let Some(content) = wanted.entry.content.as_ref() else {
            return Ok(false);
        };
        let path = wanted.path.as_str();
        let target = match self.local().target(path) {
            Ok(target) => target,
            Err(e) => return self.refused(path, e, report).map(|()| false),
        };
        self.check_folder()?;
        let needed = content.size.saturating_add(self.config.reserve_bytes);
        if fsutil::free_space(&self.config.root)? < needed {
            return Err(Stop::Status(Status::DiskFull));
        }
        let (temporary, file) = match self.local().temporary() {
            Ok(temporary) => temporary,
            Err(e) => return self.refused(path, e.into(), report).map(|()| false),
        };
        let mut into = Sink::new(temporary.clone(), file, self.config.removable);
        self.step(Step::Downloading(path));
        let fetched = self.fetch(&content.hash, sources.get(&content.hash), &mut into);
        let discard_temporary = || {
            let _ = fs::remove_file(&temporary);
        };
        if let Err(stop) = fetched {
            drop(into);
            discard_temporary();
            return Err(stop);
        }
        let complete = fsutil::hash_file_while(&temporary, self.present())
            .is_ok_and(|(h, size)| h == content.hash && size == content.size);
        if !complete {
            drop(into);
            discard_temporary();
            report.pending += 1;
            return Ok(false);
        }
        let keeps = self.keeps_permissions;
        // None: the system's default, or what the replaced file has
        let mode = match wanted.local {
            Some(local) if keeps => Some(permissions::target(local.mode, local.mine, content)),
            _ => content.mode.filter(|_| keeps),
        };
        let finished = into.into_file().and_then(|file| {
            let executable = content.executable && keeps;
            fsutil::finish_file(&file, executable, mode, content.modified_ms)
        });
        if let Err(e) = finished {
            discard_temporary();
            return self.refused(path, e.into(), report).map(|()| false);
        }
        self.step(Step::Downloaded(path));
        // the folder may have gone while the content was received
        if let Err(stop) = self.check_folder() {
            discard_temporary();
            return Err(stop);
        }
        // What was read here before is not of the file which comes: on Windows it can show the
        // same size and times, as it gets the creation time of the one it replaces. Forgotten
        // first, so that a process which stops in between does not keep it either.
        self.db.forget_cached(path)?;
        let installed = match &wanted.expected {
            None => self.local().install_new(&temporary, path),
            Some(expected) => self
                .local()
                .replace(&temporary, path, expected, mode.is_none()),
        };
        match installed {
            Ok(true) => {
                let mut base = base_of(&wanted.entry);
                let shown = fs::symlink_metadata(&target)
                    .ok()
                    .and_then(|meta| fsutil::mode(&meta))
                    .filter(|_| keeps);
                base.mode = shown.map(|shown| {
                    let (asked, mine) = match (mode, wanted.local) {
                        (Some(mode), Some(local)) => (mode, local.mine),
                        _ => (shown, 0),
                    };
                    permissions::agreed(shown, asked, mine, content)
                });
                // a change of this device's which the server does not have is sent next
                report.pending += u32::from(base.mode != shown);
                self.record(path, base)?;
                sources.insert(content.hash.clone(), target);
                report.downloaded += 1;
                return Ok(true);
            }
            // Something else is there now: the next cycle compares again.
            Ok(false) => {
                discard_temporary();
                report.pending += 1;
            }
            Err(e) => {
                discard_temporary();
                self.refused(path, e, report)?;
            }
        }
        Ok(false)
    }

    fn fetch(&self, hash: &str, source: Option<&PathBuf>, into: &mut Sink) -> Result<(), Stop> {
        // The result is checked against the hash afterwards either way.
        let same = |s: &&PathBuf| {
            fsutil::hash_file_while(s, self.present()).is_ok_and(|h| h.0 == hash)
        };
        if let Some(source) = source.filter(same) {
            let mut from = While::new(File::open(source)?, self.present());
            let copied = io::copy(&mut from, into).and_then(|_| into.flush());
            if copied.is_err() {
                self.check_folder()?;
            }
            return Ok(copied?);
        }
        let mut recording = Recording {
            into: While::new(into, self.not_held()),
            disk_full: false,
        };
        let received = self
            .remote
            .download(&self.config.folder_id, hash, &mut recording);
        let written = recording.flush();
        if recording.disk_full {
            return Err(Stop::Status(Status::DiskFull));
        }
        if received.is_err() || written.is_err() {
            // the receiving may have been ended because the folder is held back now
            self.check_folder()?;
        }
        received?;
        Ok(written?)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub local_files: u64,
    pub local_bytes: u64,
    pub remote_files: u64,
    pub remote_bytes: u64,
    pub unsyncable: Vec<Problem>,
    pub different: u64,
    /// Sorted.
    pub different_paths: Vec<String>,
    pub local_only: u64,
    pub remote_only: u64,
    pub local_only_bytes: u64,
    pub remote_only_bytes: u64,
}

/// Changes nothing.
pub fn preview(config: &EngineConfig, remote: &dyn Remote) -> Result<Preview, EngineError> {
    preview_listed(config, remote, None)
}

/// [`preview`] with `list` as the folder's for all devices, where it is about to be written; None:
/// as the folder has it.
pub fn preview_listed(
    config: &EngineConfig,
    remote: &dyn Remote,
    list: Option<&[String]>,
) -> Result<Preview, EngineError> {
    let mut since = 0;
    let mut server = BTreeMap::new();
    let folder = loop {
        let query = ChangesQuery {
            since,
            ..ChangesQuery::default()
        };
        let response = remote.changes(&config.folder_id, &query)?;
        for entry in response.changes {
            server.insert(entry.path.clone(), entry);
        }
        if !response.more || response.next <= since {
            break response.folder;
        }
        since = response.next;
    };
    let (_, excludes) = exclusions(config, &folder, list)
        .map_err(|e| EngineError::Config(e.to_string()))?;
    server.retain(|path, e| {
        e.is_live()
            && e.kind != EntryKind::Unknown
            && !excludes.is_excluded(path, e.kind == EntryKind::Dir)
    });
    let preferred: BTreeSet<String> = server.keys().cloned().collect();
    let mut scan = scan::scan(&scan::Options {
        root: &config.root,
        excludes: &excludes,
        quiet: Duration::ZERO,
        permissions: config.permissions,
        preferred: &preferred,
        cache: &HashMap::new(),
        interrupt: &Interrupt::default(),
        present: &|| true,
        media_store: config.media_store,
    })?;
    if config.app_settings {
        app_settings::check_files(&config.root, &mut scan);
    }
    let mut preview = Preview {
        unsyncable: scan.problems.clone(),
        ..Preview::default()
    };
    for (path, found) in &scan.files {
        if scan.blank.contains(path) {
            continue;
        }
        if let Found::File { hash, size, .. } = found {
            preview.local_files += 1;
            preview.local_bytes += size;
            match server.get(path).and_then(|e| e.content.as_ref()) {
                None => {
                    preview.local_only += 1;
                    preview.local_only_bytes += size;
                }
                // neither side's replaces the other's in a list of words of 「アプリの設定」: it gets both
                Some(other)
                    if other.hash != *hash
                        && !(config.app_settings
                            && pinohub_sync_protocol::app_settings::is_merged(path)) =>
                {
                    preview.different += 1;
                    preview.different_paths.push(path.clone());
                }
                Some(_) => {}
            }
        }
    }
    for (path, entry) in &server {
        let Some(content) = &entry.content else {
            continue;
        };
        preview.remote_files += 1;
        preview.remote_bytes += content.size;
        if !matches!(scan.files.get(path), Some(Found::File { .. })) || scan.blank.contains(path) {
            preview.remote_only += 1;
            preview.remote_only_bytes += content.size;
        }
    }
    Ok(preview)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddError {
    NotAFolder,
    WholeDisk,
    /// Inside, around or the same as a synchronised folder.
    Overlaps(PathBuf),
    /// It (or a folder above it) has the marker of a sync folder.
    Synchronised(PathBuf),
}

impl fmt::Display for AddError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddError::NotAFolder => f.write_str("not a folder"),
            AddError::WholeDisk => f.write_str("a whole disk cannot be synchronised"),
            AddError::Overlaps(p) => write!(f, "overlaps a synchronised folder: {}", p.display()),
            AddError::Synchronised(p) => write!(f, "already synchronised: {}", p.display()),
        }
    }
}

impl std::error::Error for AddError {}

/// Sync folders are not nested.
pub fn check_new_root(root: &Path, synced: &[PathBuf]) -> Result<(), AddError> {
    let real = fs::canonicalize(root).map_err(|_| AddError::NotAFolder)?;
    if !real.is_dir() {
        return Err(AddError::NotAFolder);
    }
    if real.parent().is_none() {
        return Err(AddError::WholeDisk);
    }
    for other in synced {
        let other_real = fs::canonicalize(other).unwrap_or_else(|_| other.clone());
        if real.starts_with(&other_real) || other_real.starts_with(&real) {
            return Err(AddError::Overlaps(other.clone()));
        }
    }
    for above in real.ancestors() {
        if marker::read(above).is_ok_and(|m| m.is_some()) {
            return Err(AddError::Synchronised(above.to_owned()));
        }
    }
    Ok(())
}
