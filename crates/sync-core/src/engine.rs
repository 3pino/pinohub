//! One sync folder of one device.
//!
//! A cycle: check the folder and its marker, receive the server's changes, read the local folder,
//! compare the three states, stop if a large change waits for a person, send, then change local
//! files, and record each path only after its files are done. A cycle can stop anywhere; the next
//! one starts from what is on disk and comes to the same result.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pinohub_sync_protocol::api::{
    ChangesQuery, Choice, CommitRequest, NewContent, Op, OpResult, PendingAction, PendingRequest,
    ResolveRequest,
};
use pinohub_sync_protocol::exclude::Excludes;
use pinohub_sync_protocol::path as names;
use pinohub_sync_protocol::{
    hash, rules, Conflict, Entry, EntryKind, FolderInfo, FolderState, MassCounts,
};
use serde::{Deserialize, Serialize};

use crate::apply::{DirRemoval, Local, Refused};
use crate::db::{BaseEntry, Db, DbError};
use crate::fsutil::{self, join_rel};
use crate::marker::{self, MarkerState};
use crate::plan::{self, base_of, Action, Plan};
use crate::remote::{Remote, RemoteError};
use crate::scan::{self, Found, Problem, ProblemKind, Scan};
use crate::{Observer, Step};

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// The server's id of the sync folder.
    pub folder_id: String,
    /// The local folder.
    pub root: PathBuf,
    /// The state database, outside the folder.
    pub state_db: PathBuf,
    /// This device's name, for the history and the names of copies.
    pub device: String,
    /// Files modified more recently than this are left for later.
    pub quiet: Duration,
    /// Free space to leave on the disk besides the file being received.
    pub reserve_bytes: u64,
    /// How long removed files stay in `.pino-sync/trash`.
    pub trash_keep: Duration,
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
            quiet: Duration::from_secs(3),
            reserve_bytes: 1 << 30,
            trash_keep: Duration::from_secs(7 * 24 * 60 * 60),
        }
    }
}

/// Which way a large change goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Direction {
    /// This device's files changed; "apply" sends it.
    Outgoing,
    /// The server's files changed; "apply" changes this device.
    Incoming,
    /// The server saw it on the share and waits itself.
    Share,
}

/// A large change which waits for [`Engine::approve`] ("apply") or [`Engine::revert`] ("undo").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MassChange {
    pub direction: Direction,
    pub counts: MassCounts,
    /// Names exactly this change.
    pub token: String,
}

/// (direction, whether a deletion, path)
type Key = (Direction, bool, String);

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
    Paused,
    NeedsConfirm(MassChange),
    /// The server cannot be reached, or its storage is away.
    Offline(String),
    /// The local folder or its marker is not there. Nothing is taken as deleted.
    FolderMissing,
    /// The sync folder is not there on the server.
    RemoteFolderMissing,
    /// Not enough space, here or on the server.
    DiskFull,
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub status: Status,
    pub uploaded: u32,
    pub downloaded: u32,
    pub deleted_local: u32,
    pub deleted_remote: u32,
    pub new_conflicts: u32,
    /// Open conflicts of the folder when the cycle began.
    pub conflicts: u64,
    /// Paths left for a later cycle.
    pub pending: u32,
    pub problems: Vec<Problem>,
}

impl SyncReport {
    /// Whether the cycle changed anything, here or on the server.
    pub fn changed(&self) -> bool {
        self.uploaded
            + self.downloaded
            + self.deleted_local
            + self.deleted_remote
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

/// Why a cycle ends early.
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
        Stop::Error(e.into())
    }
}

/// A file to receive.
struct Wanted {
    path: String,
    entry: Entry,
    expected: Option<String>,
}

/// Remembers why writing a download failed.
struct Recording<'a> {
    file: &'a mut File,
    disk_full: bool,
}

impl Write for Recording<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes);
        if let Err(e) = &written {
            self.disk_full |= fsutil::is_disk_full(e);
        }
        written
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

struct Look {
    base: BTreeMap<String, BaseEntry>,
    scan: Scan,
    plan: Plan,
}

pub struct Engine {
    config: EngineConfig,
    remote: Arc<dyn Remote>,
    db: Db,
    observer: Option<Observer>,
    trash_cleaned: Option<Instant>,
}

fn absolute(config: &mut EngineConfig) -> Result<(), EngineError> {
    config.root = std::path::absolute(&config.root)?;
    config.state_db = std::path::absolute(&config.state_db)?;
    if config.state_db.starts_with(&config.root)
        && !config.state_db.starts_with(marker::dir(&config.root))
    {
        return Err(EngineError::Config(
            "the state database must not be in the synchronised folder".into(),
        ));
    }
    Ok(())
}

impl Engine {
    /// Starts synchronising a folder: writes its marker. Fails on the folder of another sync.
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

    /// Continues a folder which was added before. A missing folder is reported by each cycle.
    pub fn open(mut config: EngineConfig, remote: Arc<dyn Remote>) -> Result<Self, EngineError> {
        absolute(&mut config)?;
        let db = Db::open(&config.state_db, &config.folder_id)?;
        Ok(Self {
            config,
            remote,
            db,
            observer: None,
            trash_cleaned: None,
        })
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

    /// The large change of this device which waits for a person, if any.
    pub fn pending_confirmation(&self) -> Result<Option<MassChange>, EngineError> {
        Ok(self.db.meta_json::<Pending>("pending")?.map(|p| p.change))
    }

    /// "Apply": the large change shown with `token` may happen. Call [`Engine::sync_once`] next.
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

    /// One cycle. What keeps it from running is in the report's status.
    pub fn sync_once(&mut self) -> Result<SyncReport, EngineError> {
        let mut report = SyncReport::default();
        match self.cycle(&mut report) {
            Ok(()) if report.pending > 0 => report.status = Status::Syncing,
            Ok(()) => report.status = Status::UpToDate,
            Err(Stop::Status(status)) => report.status = status,
            Err(Stop::Error(e)) => return Err(e),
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

    /// Stops synchronising the folder. Its files stay, here and on the server.
    pub fn remove(self) -> Result<(), EngineError> {
        if marker::check(&self.config.root, &self.config.folder_id) == MarkerState::Ok {
            self.local().recover(&mut Vec::new())?;
            marker::remove(&self.config.root)?;
        }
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
        }
    }

    fn step(&self, step: Step<'_>) {
        if let Some(observer) = &self.observer {
            observer(step);
        }
    }

    fn check_folder(&self) -> Result<(), Stop> {
        match marker::check(&self.config.root, &self.config.folder_id) {
            MarkerState::Ok => Ok(()),
            MarkerState::Missing | MarkerState::Other => Err(Stop::Status(Status::FolderMissing)),
        }
    }

    fn cycle(&mut self, report: &mut SyncReport) -> Result<(), Stop> {
        if self.db.meta("paused")?.is_some() {
            return Err(Stop::Status(Status::Paused));
        }
        self.check_folder()?;
        self.local().recover(&mut report.problems)?;
        let folder = self.pull()?;
        report.conflicts = folder.conflicts;
        match folder.status {
            FolderState::Ok => {}
            FolderState::Missing => return Err(Stop::Status(Status::RemoteFolderMissing)),
            FolderState::NeedsConfirm { counts, token } => {
                let change = MassChange {
                    direction: Direction::Share,
                    counts,
                    token,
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
        let excludes = Excludes::new(&folder.settings.excludes)
            .map_err(|e| Stop::Status(Status::Failed(e.to_string())))?;
        let server = self.server_view(&excludes, &mut report.problems)?;
        self.forget_excluded(&excludes)?;
        self.adopt_intents(&server)?;
        let mut look = self.look(&excludes, &server)?;
        if look
            .plan
            .actions
            .iter()
            .any(|a| matches!(a, Action::DeleteRemote { .. }))
        {
            // A second reading, so that a move which happened during the first one is not sent as
            // a deletion.
            look = self.look(&excludes, &server)?;
        }
        self.step(Step::Scanned);
        self.check_folder()?;
        report.pending += look.scan.pending;
        report.problems.append(&mut look.scan.problems.clone());
        report.problems.append(&mut look.plan.problems);
        let allow_mass = self.check_mass(&look)?;
        self.db.remove_meta("pending")?;
        self.execute(look, &server, &excludes, allow_mass, report)?;
        self.db.remove_meta("approved")?;
        if self
            .trash_cleaned
            .is_none_or(|at| at.elapsed() > Duration::from_secs(3600))
        {
            self.local().clean_trash(self.config.trash_keep);
            self.trash_cleaned = Some(Instant::now());
        }
        Ok(())
    }

    /// Receives the server's changes.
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
                // The server's history is not the one seen before: join both sides anew.
                self.db.reset_sync_state()?;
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

    /// The server's entries which can be used here.
    fn server_view(
        &self,
        excludes: &Excludes,
        problems: &mut Vec<Problem>,
    ) -> Result<BTreeMap<String, Entry>, Stop> {
        let mut entries = self.db.remote_all()?;
        entries.retain(|path, entry| {
            let usable = names::check_path(path).is_ok()
                && match entry.kind {
                    EntryKind::File => entry
                        .content
                        .as_ref()
                        .is_some_and(|c| hash::is_hash(&c.hash)),
                    EntryKind::Dir | EntryKind::Deleted => true,
                };
            if !usable {
                problems.push(Problem {
                    path: path.clone(),
                    kind: ProblemKind::BadServerEntry,
                });
            }
            usable && !excludes.is_excluded(path, entry.kind == EntryKind::Dir)
        });
        Ok(entries)
    }

    /// An excluded path is no longer followed; that is not a deletion.
    fn forget_excluded(&self, excludes: &Excludes) -> Result<(), DbError> {
        for (path, base) in self.db.base_all()? {
            if excludes.is_excluded(&path, base.dir) {
                self.db.remove_base(&path)?;
            }
        }
        Ok(())
    }

    /// A content sent in a cycle which did not learn the result, and now current, was accepted:
    /// later edits of the file build on it.
    fn adopt_intents(&self, server: &BTreeMap<String, Entry>) -> Result<(), DbError> {
        let intents = self.db.intents()?;
        if intents.is_empty() {
            return Ok(());
        }
        let base = self.db.base_all()?;
        for (path, sent) in intents {
            let Some(entry) = server.get(&path) else {
                continue;
            };
            let accepted = entry.content.as_ref().is_some_and(|c| c.hash == sent);
            if accepted && base.get(&path).is_none_or(|b| b.version != entry.version) {
                self.record(&path, base_of(entry))?;
            }
        }
        self.db.clear_intents()
    }

    fn record(&self, path: &str, mut base: BaseEntry) -> Result<(), DbError> {
        base.synced_ms = fsutil::now_ms();
        self.db.set_base(path, &base)
    }

    /// Reads the local folder and compares.
    fn look(&self, excludes: &Excludes, server: &BTreeMap<String, Entry>) -> Result<Look, Stop> {
        let base = self.db.base_all()?;
        let preferred: BTreeSet<String> = base
            .keys()
            .chain(server.iter().filter(|(_, e)| e.is_live()).map(|(p, _)| p))
            .cloned()
            .collect();
        let cache = self.db.cache_all()?;
        let scan = scan::scan(&scan::Options {
            root: &self.config.root,
            excludes,
            quiet: self.config.quiet,
            preferred: &preferred,
            cache: &cache,
        })
        .map_err(|_| Stop::Status(Status::FolderMissing))?;
        self.db.save_cache(&cache, &scan.cache)?;
        let plan = plan::plan(&base, &scan, server, &self.db.kept()?);
        Ok(Look { base, scan, plan })
    }

    /// Stops on a large change which is not approved. Returns whether this device's own large
    /// change is approved.
    fn check_mass(&self, look: &Look) -> Result<bool, Stop> {
        let approved = self.approved()?;
        let mut allow = false;
        for direction in [Direction::Outgoing, Direction::Incoming] {
            let found = destructive(direction, look);
            let approves = |keys: &BTreeSet<Key>| !keys.is_empty() && keys.is_subset(&approved);
            let covered = approves(&found.keys);
            if direction == Direction::Outgoing {
                allow = covered || approves(&found.all);
            }
            if rules::is_mass_change(&found.counts, found.empties) && !covered {
                return Err(self.wait_for_person(direction, found.counts, found.keys)?);
            }
        }
        Ok(allow)
    }

    fn wait_for_person(
        &self,
        direction: Direction,
        counts: MassCounts,
        keys: BTreeSet<Key>,
    ) -> Result<Stop, DbError> {
        let text = serde_json::to_vec(&keys).map_err(|e| DbError(e.to_string()))?;
        let change = MassChange {
            direction,
            counts,
            token: hash::hash_bytes(&text),
        };
        self.db.set_meta_json(
            "pending",
            &Pending {
                change: change.clone(),
                keys,
            },
        )?;
        Ok(Stop::Status(Status::NeedsConfirm(change)))
    }

    fn execute(
        &mut self,
        look: Look,
        server: &BTreeMap<String, Entry>,
        excludes: &Excludes,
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
        let mut wanted = Vec::new();
        self.send(&look, server, allow_mass, report, &mut wanted)?;
        self.change_local(&look, excludes, wanted, report)
    }

    /// Uploads the new contents and commits this device's changes.
    fn send(
        &mut self,
        look: &Look,
        server: &BTreeMap<String, Entry>,
        allow_mass: bool,
        report: &mut SyncReport,
        wanted: &mut Vec<Wanted>,
    ) -> Result<(), Stop> {
        let folder = self.config.folder_id.clone();
        let mut puts = Vec::new();
        for action in &look.plan.actions {
            let Action::Put { path, base } = action else {
                continue;
            };
            let Some(Found::File {
                hash,
                size,
                executable,
                modified_ms,
            }) = look.scan.files.get(path)
            else {
                continue;
            };
            let known = look.base.get(path).filter(|b| !b.dir);
            let executable = executable.unwrap_or_else(|| match known {
                Some(b) => b.executable,
                None => server
                    .get(path)
                    .and_then(|e| e.content.as_ref())
                    .is_some_and(|c| c.executable),
            });
            puts.push((
                path,
                base,
                hash,
                *size,
                executable,
                *modified_ms,
                known.map(|b| b.synced_ms),
            ));
        }
        let failed = self.upload(
            puts.iter().map(|p| (p.0.as_str(), p.2.as_str(), p.3)),
            report,
        )?;
        puts.retain(|p| !failed.contains(p.2.as_str()));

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
        for (path, base, hash, size, executable, modified_ms, synced_ms) in &puts {
            ops.push(Op::Put {
                path: (*path).clone(),
                base: (*base).clone(),
                content: NewContent {
                    hash: (*hash).clone(),
                    size: *size,
                    executable: *executable,
                    modified_ms: *modified_ms,
                    edit_age_ms: rules::edit_age(
                        *modified_ms,
                        *synced_ms,
                        look.scan.started_ms,
                        now,
                    ),
                },
            });
        }
        if ops.is_empty() {
            return Ok(());
        }
        self.db
            .set_intents(puts.iter().map(|p| (p.0.as_str(), p.2.as_str())))?;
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
            let keys = destructive(Direction::Outgoing, look).all;
            return Err(self.wait_for_person(Direction::Outgoing, counts, keys)?);
        }
        if response.results.len() != request.ops.len() {
            let message = "the server answered another number of operations".to_owned();
            return Err(Stop::Status(Status::Failed(message)));
        }
        // One transaction: a first synchronisation has thousands of results.
        self.db.batch(|db| {
            for (op, result) in request.ops.iter().zip(response.results) {
                self.step(Step::Recording(op.path()));
                self.sent(op, result, look, report, wanted)?;
            }
            db.set_head(&response.head)?;
            db.clear_intents()
        })?;
        Ok(())
    }

    /// Records the result of one operation.
    fn sent(
        &self,
        op: &Op,
        result: OpResult,
        look: &Look,
        report: &mut SyncReport,
        wanted: &mut Vec<Wanted>,
    ) -> Result<(), DbError> {
        match (op, result) {
            (Op::Put { path, content, .. }, OpResult::Applied { entry }) => {
                self.record(
                    path,
                    BaseEntry {
                        dir: false,
                        hash: content.hash.clone(),
                        executable: content.executable,
                        version: entry.version,
                        synced_ms: 0,
                    },
                )?;
                report.uploaded += 1;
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
                    });
                } else {
                    report.pending += 1;
                }
            }
            (Op::Mkdir { path }, OpResult::Applied { entry }) if entry.kind == EntryKind::Dir => {
                self.record(path, base_of(&entry))?;
                self.db.remove_kept(path)?;
            }
            (Op::Delete { path, .. }, OpResult::Applied { .. }) => {
                if look.base.get(path).is_some_and(|b| !b.dir) {
                    report.deleted_remote += 1;
                }
                self.db.remove_base(path)?;
            }
            (op, OpResult::Rejected { code, message }) => report.problems.push(Problem {
                path: op.path().to_owned(),
                kind: ProblemKind::Rejected(format!("{code}: {message}")),
            }),
            // It changed on the server meanwhile: the next cycle sees how.
            _ => report.pending += 1,
        }
        Ok(())
    }

    /// Uploads what the server does not have. Returns the contents which could not be sent.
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
            self.step(Step::Uploading(path));
            let opened = self
                .local()
                .target(path)
                .ok()
                .and_then(|full| File::open(full).ok())
                // a folder can be opened on Linux, but not read
                .filter(|file| file.metadata().is_ok_and(|m| m.is_file()));
            let sent = match opened {
                Some(file) => self
                    .remote
                    .upload(folder, &hash, size, Box::new(file.take(size))),
                None => Err(RemoteError::HashMismatch),
            };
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

    /// Changes the local folder: deletions first, then renames, folders and files.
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
                    match self.local().remove_file(path, hash) {
                        Ok(Some(trashed)) => {
                            self.db.remove_base(path)?;
                            report.deleted_local += 1;
                            sources.insert(hash.clone(), trashed);
                        }
                        Ok(None) => {
                            self.db.forget_cached(path)?;
                            report.pending += 1;
                        }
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
                } => wanted.push(Wanted {
                    path: path.clone(),
                    entry: entry.clone(),
                    expected: expected.clone(),
                }),
                _ => {}
            }
        }
        remove_dirs.sort_by_key(|p| std::cmp::Reverse(names::depth(p)));
        for path in remove_dirs {
            match self.local().remove_dir(path, excludes) {
                Ok(removal) => {
                    self.db.remove_base(path)?;
                    if removal == DirRemoval::KeptExcluded {
                        self.db.add_kept(path)?;
                    } else {
                        self.db.remove_kept(path)?;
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
            // first the records: without them the old paths are never taken as deleted
            self.db.remove_base_tree(path)?;
            match self.local().set_aside(path) {
                Ok(()) => report.pending += 1,
                Err(e) => self.refused(path, e, report)?,
            }
        }
        make_dirs.sort_by_key(|(path, _)| names::depth(path));
        for (path, entry) in make_dirs {
            match self.local().make_dir(path) {
                Ok(true) => {
                    self.record(path, base_of(entry))?;
                    self.db.remove_kept(path)?;
                }
                Ok(false) => report.pending += 1,
                Err(e) => self.refused(path, e, report)?,
            }
        }
        for file in wanted {
            self.receive(&file, &mut sources, report)?;
        }
        Ok(())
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

    /// Receives one file into a temporary file and moves it into place.
    fn receive(
        &self,
        wanted: &Wanted,
        sources: &mut HashMap<String, PathBuf>,
        report: &mut SyncReport,
    ) -> Result<(), Stop> {
        let Some(content) = wanted.entry.content.as_ref() else {
            return Ok(());
        };
        let path = wanted.path.as_str();
        let target = match self.local().target(path) {
            Ok(target) => target,
            Err(e) => return self.refused(path, e, report),
        };
        let needed = content.size.saturating_add(self.config.reserve_bytes);
        if fsutil::free_space(&self.config.root)? < needed {
            return Err(Stop::Status(Status::DiskFull));
        }
        let (temporary, mut file) = match self.local().temporary() {
            Ok(temporary) => temporary,
            Err(e) => return self.refused(path, e.into(), report),
        };
        self.step(Step::Downloading(path));
        let fetched = self.fetch(&content.hash, sources.get(&content.hash), &mut file);
        let discard_temporary = || {
            let _ = fs::remove_file(&temporary);
        };
        if let Err(stop) = fetched {
            drop(file);
            discard_temporary();
            return Err(stop);
        }
        let complete = fsutil::hash_file(&temporary)
            .is_ok_and(|(h, size)| h == content.hash && size == content.size);
        if !complete {
            drop(file);
            discard_temporary();
            report.pending += 1;
            return Ok(());
        }
        if let Err(e) = fsutil::finish_file(&file, content.executable, content.modified_ms) {
            drop(file);
            discard_temporary();
            return self.refused(path, e.into(), report);
        }
        drop(file);
        self.step(Step::Downloaded(path));
        let installed = match &wanted.expected {
            None => self.local().install_new(&temporary, path),
            Some(expected) => self.local().replace(&temporary, path, expected),
        };
        match installed {
            Ok(true) => {
                self.record(path, base_of(&wanted.entry))?;
                sources.insert(content.hash.clone(), target);
                report.downloaded += 1;
            }
            // Something else is there now: the next cycle compares again.
            Ok(false) => {
                discard_temporary();
                self.db.forget_cached(path)?;
                report.pending += 1;
            }
            Err(e) => {
                discard_temporary();
                self.refused(path, e, report)?;
            }
        }
        Ok(())
    }

    fn fetch(&self, hash: &str, source: Option<&PathBuf>, file: &mut File) -> Result<(), Stop> {
        // The result is checked against the hash afterwards either way.
        if let Some(source) = source.filter(|s| fsutil::hash_file(s).is_ok_and(|h| h.0 == hash)) {
            io::copy(&mut File::open(source)?, file)?;
            return Ok(());
        }
        let mut recording = Recording {
            file,
            disk_full: false,
        };
        let received = self
            .remote
            .download(&self.config.folder_id, hash, &mut recording);
        if recording.disk_full {
            return Err(Stop::Status(Status::DiskFull));
        }
        Ok(received?)
    }

    /// "Undo": brings back what the large change shown with `token` would remove or replace. The
    /// contents it replaces are kept in the server's history.
    pub fn revert(&mut self, token: &str) -> Result<SyncReport, EngineError> {
        let pending = self.take_pending(token)?;
        match pending.change.direction {
            Direction::Share => self.remote.pending(
                &self.config.folder_id,
                &PendingRequest {
                    action: PendingAction::Restore,
                    token: token.to_owned(),
                },
            )?,
            direction => match self.undo(direction, &pending.keys) {
                Ok(()) => {}
                Err(Stop::Status(status)) => {
                    return Ok(SyncReport {
                        status,
                        ..SyncReport::default()
                    })
                }
                Err(Stop::Error(e)) => return Err(e),
            },
        }
        self.db.remove_meta("pending")?;
        self.sync_once()
    }

    fn undo(&mut self, direction: Direction, keys: &BTreeSet<Key>) -> Result<(), Stop> {
        self.check_folder()?;
        let mut report = SyncReport::default();
        self.local().recover(&mut report.problems)?;
        let folder = self.pull()?;
        let excludes = Excludes::new(&folder.settings.excludes)
            .map_err(|e| Stop::Status(Status::Failed(e.to_string())))?;
        let server = self.server_view(&excludes, &mut report.problems)?;
        let look = self.look(&excludes, &server)?;
        // Without a record, the next cycle takes each side's own as new, and deletes nothing.
        let deletes = keys.iter().any(|k| k.1);
        for (_, deleted, path) in keys {
            if *deleted {
                self.db.remove_base(path)?;
            }
        }
        if deletes {
            // and the folders which went with the files
            for (path, base) in &look.base {
                let gone = match direction {
                    Direction::Outgoing => !look.scan.files.contains_key(path),
                    _ => server.get(path).is_none_or(|e| !e.is_live()),
                };
                if base.dir && gone {
                    self.db.remove_base(path)?;
                }
            }
        }
        for (_, deleted, path) in keys {
            if *deleted {
                continue;
            }
            let Some(Found::File {
                hash,
                size,
                executable,
                modified_ms,
            }) = look.scan.files.get(path)
            else {
                continue;
            };
            let Some(known) = look.base.get(path).filter(|b| !b.dir) else {
                continue;
            };
            let content = NewContent {
                hash: hash.clone(),
                size: *size,
                executable: executable.unwrap_or(known.executable),
                modified_ms: *modified_ms,
                edit_age_ms: None,
            };
            let failed = self.upload(
                [(path.as_str(), hash.as_str(), *size)].into_iter(),
                &mut report,
            )?;
            if !failed.is_empty() {
                continue;
            }
            let current = server.get(path);
            let op = match direction {
                // keep the unwanted content in the history, then bring the old one back
                Direction::Outgoing => Op::Archive {
                    path: path.clone(),
                    content,
                },
                // make this device's content current again
                _ => Op::Put {
                    path: path.clone(),
                    content,
                    base: current.filter(|e| e.is_live()).map(|e| e.version.clone()),
                },
            };
            let request = CommitRequest {
                device: self.config.device.clone(),
                ops: vec![op],
                allow_mass_change: true,
            };
            let response = self.remote.commit(&self.config.folder_id, &request)?;
            match response.results.into_iter().next() {
                Some(OpResult::Archived) => {
                    let Some(entry) = current
                        .filter(|e| e.content.as_ref().is_some_and(|c| c.hash == known.hash))
                    else {
                        // the server moved on: the next cycle compares again
                        continue;
                    };
                    let wanted = Wanted {
                        path: path.clone(),
                        entry: entry.clone(),
                        expected: Some(hash.clone()),
                    };
                    self.receive(&wanted, &mut HashMap::new(), &mut report)?;
                }
                Some(OpResult::Applied { entry }) => {
                    self.record(path, base_of(&entry))?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// What a plan removes or replaces.
struct Destructive {
    /// Without moves: what is shown, and what "undo" brings back.
    keys: BTreeSet<Key>,
    /// With the old paths of moves.
    all: BTreeSet<Key>,
    counts: MassCounts,
    /// Whether no file is left.
    empties: bool,
}

fn destructive(direction: Direction, look: &Look) -> Destructive {
    let mut deleted: Vec<(&str, &str)> = Vec::new();
    let mut added: Vec<&str> = Vec::new();
    let mut changed: Vec<&str> = Vec::new();
    let mut new_files = 0u64;
    let files = |path: &str| look.base.get(path).filter(|b| !b.dir);
    for action in &look.plan.actions {
        match (direction, action) {
            (
                Direction::Outgoing,
                Action::DeleteRemote {
                    path, dir: false, ..
                },
            ) => {
                if let Some(base) = files(path) {
                    deleted.push((path, &base.hash));
                }
            }
            (Direction::Outgoing, Action::Put { path, .. }) => {
                let Some(Found::File { hash, .. }) = look.scan.files.get(path) else {
                    continue;
                };
                match files(path) {
                    None => added.push(hash),
                    Some(base) if base.hash != *hash => changed.push(path),
                    Some(_) => {}
                }
            }
            (Direction::Incoming, Action::DeleteLocalFile { path, hash }) => {
                deleted.push((path, hash));
            }
            (
                Direction::Incoming,
                Action::Download {
                    path,
                    entry,
                    expected,
                },
            ) => {
                let Some(content) = &entry.content else {
                    continue;
                };
                match expected {
                    None => {
                        added.push(&content.hash);
                        new_files += 1;
                    }
                    Some(old) if *old != content.hash => changed.push(path),
                    Some(_) => {}
                }
            }
            _ => {}
        }
    }
    let empties = !deleted.is_empty()
        && match direction {
            Direction::Outgoing => look.scan.file_count() == 0 && look.scan.pending == 0,
            _ => look.scan.file_count() + new_files <= deleted.len() as u64,
        };
    let moved = rules::moved(deleted.iter().map(|d| d.1), added);
    let mut keys = BTreeSet::new();
    let mut all = BTreeSet::new();
    for ((path, _), moved) in deleted.iter().zip(moved) {
        let key = (direction, true, (*path).to_owned());
        // In a folder which would be left without a file, moves count too.
        if !moved || empties {
            keys.insert(key.clone());
        }
        all.insert(key);
    }
    let removed = keys.len() as u64;
    for path in &changed {
        let key = (direction, false, (*path).to_owned());
        keys.insert(key.clone());
        all.insert(key);
    }
    let counts = MassCounts {
        deleted: removed,
        changed: changed.len() as u64,
        total: look.base.values().filter(|b| !b.dir).count() as u64,
    };
    Destructive {
        keys,
        all,
        counts,
        empties,
    }
}

/// What adding a folder would do, to show before it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub local_files: u64,
    pub local_bytes: u64,
    pub remote_files: u64,
    pub remote_bytes: u64,
    /// Local files and folders which will not be synchronised.
    pub unsyncable: Vec<Problem>,
    /// Paths with different contents on both sides.
    pub different: u64,
}

/// Reads both sides of a folder which is not added yet; changes nothing.
pub fn preview(config: &EngineConfig, remote: &dyn Remote) -> Result<Preview, EngineError> {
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
    let excludes =
        Excludes::new(&folder.settings.excludes).map_err(|e| EngineError::Config(e.to_string()))?;
    server.retain(|path, e| e.is_live() && !excludes.is_excluded(path, e.kind == EntryKind::Dir));
    let preferred: BTreeSet<String> = server.keys().cloned().collect();
    let scan = scan::scan(&scan::Options {
        root: &config.root,
        excludes: &excludes,
        quiet: Duration::ZERO,
        preferred: &preferred,
        cache: &HashMap::new(),
    })?;
    let mut preview = Preview {
        unsyncable: scan.problems.clone(),
        ..Preview::default()
    };
    for (path, found) in &scan.files {
        if let Found::File { hash, size, .. } = found {
            preview.local_files += 1;
            preview.local_bytes += size;
            let other = server.get(path).and_then(|e| e.content.as_ref());
            preview.different += u64::from(other.is_some_and(|c| c.hash != *hash));
        }
    }
    for content in server.values().filter_map(|e| e.content.as_ref()) {
        preview.remote_files += 1;
        preview.remote_bytes += content.size;
    }
    Ok(preview)
}

/// Why a folder cannot be added.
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

/// Whether a folder can be added beside the `synced` ones: sync folders are not nested.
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
