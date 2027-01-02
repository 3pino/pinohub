//! Decides with the protocol's rules, so it is also the reference for how the real server answers.
//! "The share" is the current files of each folder.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use pinohub_sync_protocol::api::{
    code, ChangeDetail, ChangeList, ChangesQuery, ChangesResponse, Choice, CommitRequest,
    CommitResponse, CreateFolder, DeviceReport, JournalQuery, NewContent, Op, OpResult,
    PendingAction, PendingRequest, ResolveRequest, RestoreRequest, RevertMode, RevertRequest,
    RevertResponse, UpdateFolder, VersionList,
};
use pinohub_sync_protocol::app_settings::{is_merged, APPS, JOURNALS};
use pinohub_sync_protocol::exclude::{patterns, Excludes, DEFAULT_EXCLUDES};
use pinohub_sync_protocol::history::{self, Item, Step};
use pinohub_sync_protocol::lines;
use pinohub_sync_protocol::path as names;
use pinohub_sync_protocol::rules::{self, Current, DeleteDecision, MkdirDecision, PutDecision};
use pinohub_sync_protocol::{
    hash, Author, Change, ChangeKind, Conflict, ConflictPolicy, Content, Cursor, Device, Entry,
    EntryKind, FolderInfo, FolderSettings, FolderState, MassCounts, ShareEntry, ShareSummary,
    Version, Via,
};

use crate::fsutil::now_ms;
use crate::remote::{JournalPart, Remote, RemoteError, RemoteResult};

/// Small, so that the engine's reading of several pages is exercised.
const PAGE: usize = 7;
const VERSION_PAGE: usize = 10;
const HISTORY_PAGE: usize = 5;
const FILES_PAGE: usize = 7;

fn nonce() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{:x}.{:x}", now_ms(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn refuse(status: u16, code: &str) -> RemoteError {
    RemoteError::Api {
        status,
        code: code.to_owned(),
        message: code.to_owned(),
    }
}

/// This server knows a device by one string: its id, and its name unless a commit names another.
fn author(device: &str, via: Via) -> Author {
    Author {
        device: device.to_owned(),
        device_id: device.to_owned(),
        user: String::new(),
        via,
    }
}

fn check_settings(settings: &FolderSettings) -> RemoteResult<()> {
    let known = settings.conflict != ConflictPolicy::Unknown;
    if known && Excludes::of(settings).is_ok() {
        Ok(())
    } else {
        Err(refuse(400, code::BAD_REQUEST))
    }
}

/// A list which is not sent stays.
fn settings_of(old: Option<&FolderSettings>, sent: &FolderSettings) -> FolderSettings {
    let ignore = sent
        .ignore
        .clone()
        .or_else(|| old.and_then(|old| old.ignore.clone()));
    let excludes = match &ignore {
        Some(list) => list
            .iter()
            .filter(|line| !DEFAULT_EXCLUDES.contains(&line.as_str()))
            .cloned()
            .collect(),
        None => sent.excludes.clone(),
    };
    FolderSettings {
        conflict: sent.conflict,
        excludes,
        ignore,
    }
}

#[derive(Clone)]
struct Record {
    id: String,
    kind: ChangeKind,
    /// The id of the device.
    device: String,
    author: Author,
    at_ms: i64,
    target_ms: Option<i64>,
    reverted: bool,
    items: BTreeMap<String, Item>,
}

impl Record {
    fn items(&self) -> Vec<Item> {
        self.items.values().cloned().collect()
    }

    /// `was`: what was there.
    fn add(&mut self, was: Option<Entry>, entry: &Entry) {
        match self.items.get_mut(&entry.path) {
            Some(item) => item.then(entry.clone()),
            None => {
                let item = Item::new(was, entry.clone());
                self.items.insert(entry.path.clone(), item);
            }
        }
    }

    /// None: it did nothing in the end.
    fn change(&self) -> Option<Change> {
        let summary = history::summary(&self.items());
        (summary.files > 0).then(|| Change {
            id: self.id.clone(),
            kind: self.kind,
            author: self.author.clone(),
            at_ms: self.at_ms,
            counts: summary.counts,
            path: summary.path,
            files: summary.files,
            target_ms: self.target_ms,
            gap_after: false,
        })
    }
}

/// What the request being served records its changes as.
#[derive(Clone)]
struct Open {
    kind: ChangeKind,
    device: String,
    author: Author,
    target_ms: Option<i64>,
    /// The entry of the history, once something was recorded.
    at: Option<usize>,
}

#[derive(Clone)]
struct Reported {
    report: DeviceReport,
    at_ms: i64,
    synced_ms: Option<i64>,
    /// Its app is of before the conditions.
    outdated: bool,
}

#[derive(Clone)]
struct Folder {
    path: String,
    settings: FolderSettings,
    entries: BTreeMap<String, Entry>,
    /// The nonce of each position; the index is the `seq`.
    nonces: Vec<String>,
    history: Vec<(String, Version)>,
    conflicts: Vec<Conflict>,
    changes: Vec<Record>,
    open: Option<Open>,
    /// The id of the device which sent the change at each position: it has it.
    makers: BTreeMap<u64, String>,
    devices: BTreeMap<String, Reported>,
    /// Files written to the share which are not read yet.
    unread: BTreeMap<String, Content>,
    /// Files and folders removed from the share which are not read yet.
    gone: BTreeSet<String>,
    /// The large change which those make, while it waits for a person.
    waiting: Option<(MassCounts, String)>,
    /// The new files which were unread when it began to wait, and their hashes.
    raised: Option<BTreeSet<(String, String)>>,
    /// As a server of before it said the apps whose files it takes.
    apps_unsaid: bool,
    journals: BTreeMap<String, Vec<u8>>,
}

impl Folder {
    fn head(&self) -> Cursor {
        Cursor {
            seq: self.nonces.len() as u64 - 1,
            nonce: self.nonces[self.nonces.len() - 1].clone(),
        }
    }

    fn live(&self, path: &str) -> Option<&Entry> {
        self.entries.get(path).filter(|e| e.is_live())
    }

    fn content_at(&self, path: &str) -> Option<&Content> {
        self.live(path).and_then(|e| e.content.as_ref())
    }

    /// A file of the share which is written over keeps its permissions.
    fn over_share(&self, path: &str, mut content: Content) -> Content {
        if let Some(current) = self.content_at(path) {
            content.executable = current.executable;
        }
        content
    }

    fn current(&self, path: &str) -> Option<Current<'_>> {
        let entry = self.live(path)?;
        Some(match &entry.content {
            Some(c) if entry.kind == EntryKind::File => Current::File {
                version: &entry.version,
                hash: &c.hash,
                executable: c.executable,
                mode: c.mode,
                edited_ms: c.edited_ms,
            },
            _ => Current::Dir {
                version: &entry.version,
            },
        })
    }

    fn has_children(&self, path: &str) -> bool {
        self.entries
            .iter()
            .any(|(p, e)| e.is_live() && names::is_under(p, path))
    }

    fn clashes(&self, path: &str) -> bool {
        names::ancestors(path).chain([path]).any(|wanted| {
            let key = names::path_key(wanted);
            self.entries
                .iter()
                .any(|(p, e)| e.is_live() && p != wanted && names::path_key(p) == key)
        })
    }

    fn record(
        &mut self,
        path: &str,
        kind: EntryKind,
        content: Option<Content>,
        by: Author,
    ) -> Entry {
        let seq = self.nonces.len() as u64;
        let nonce = nonce();
        let entry = Entry {
            path: path.to_owned(),
            kind,
            content: content.clone(),
            version: format!("{seq}-{nonce}"),
            seq,
            at_ms: now_ms(),
            author: by.clone(),
        };
        self.nonces.push(nonce);
        let was = self.entries.insert(path.to_owned(), entry.clone());
        self.note(was.filter(Entry::is_live), &entry);
        self.history.push((
            path.to_owned(),
            Version {
                version: entry.version.clone(),
                content,
                at_ms: entry.at_ms,
                author: by,
                current: false,
            },
        ));
        entry
    }

    /// What follows is recorded as a change of this kind.
    fn begin(&mut self, kind: ChangeKind, device: &str, author: Author) {
        self.open = Some(Open {
            kind,
            device: device.to_owned(),
            author,
            target_ms: None,
            at: None,
        });
    }

    fn begin_share(&mut self) {
        self.begin(ChangeKind::Share, "", author("", Via::Share));
    }

    fn note(&mut self, was: Option<Entry>, entry: &Entry) {
        let Some(mut open) = self.open.take() else {
            return;
        };
        let now = now_ms();
        let at = open.at.unwrap_or_else(|| {
            let appends = self.changes.last().is_some_and(|last| {
                let same = last.device == open.device;
                history::appends(open.kind, last.kind, same, now - last.at_ms, last.reverted)
            });
            if !appends {
                let record = self.new_record(&open, now);
                self.changes.push(record);
            }
            self.changes.len() - 1
        });
        open.at = Some(at);
        self.changes[at].at_ms = now;
        self.changes[at].add(was, entry);
        // what a person chose or took back is not on the device which asked yet
        if open.kind == ChangeKind::Sync {
            self.makers.insert(entry.seq, open.device.clone());
        }
        self.open = Some(open);
    }

    fn new_record(&self, open: &Open, at_ms: i64) -> Record {
        Record {
            id: format!("h{}", nonce().replace('.', "-")),
            kind: open.kind,
            device: open.device.clone(),
            author: open.author.clone(),
            at_ms,
            target_ms: open.target_ms,
            reverted: false,
            items: BTreeMap::new(),
        }
    }

    fn record_of(&self, id: &str) -> Option<&Record> {
        self.changes.iter().find(|r| r.id == id)
    }

    /// The files changed since a position by others than a device.
    fn pending_of(&self, device: &str, seq: u64) -> u64 {
        self.entries
            .values()
            .filter(|e| e.seq > seq && e.kind != EntryKind::Dir)
            .filter(|e| self.makers.get(&e.seq).map(String::as_str) != Some(device))
            .count() as u64
    }

    fn devices(&self) -> Vec<Device> {
        let now = now_ms();
        self.devices
            .iter()
            .map(|(id, said)| {
                let pending = self.pending_of(id, said.report.seq);
                let report = &said.report;
                Device {
                    id: id.clone(),
                    name: report.name.clone(),
                    mobile: report.mobile,
                    status: rules::device_status(
                        report.paused,
                        report.syncing,
                        now - said.at_ms,
                        pending,
                    ),
                    pending,
                    synced_ms: said.synced_ms,
                    outdated: said.outdated,
                }
            })
            .collect()
    }

    /// Records content in the history without making it current.
    /// Returns the version which has the content.
    fn keep(&mut self, path: &str, content: Content, by: Author) -> String {
        let there = self
            .history
            .iter()
            .find(|(p, v)| p == path && v.content.as_ref().is_some_and(|c| c.hash == content.hash));
        if let Some((_, version)) = there {
            return version.version.clone();
        }
        let version = format!("kept-{}", nonce());
        self.history.push((
            path.to_owned(),
            Version {
                version: version.clone(),
                content: Some(content),
                at_ms: now_ms(),
                author: by,
                current: false,
            },
        ));
        version
    }

    fn is_dir(&self, path: &str) -> bool {
        self.live(path).is_some_and(|e| e.kind == EntryKind::Dir)
    }

    /// Whether the share has, at a path, above it or below it, a write which is not read yet.
    /// Nothing there is overwritten, removed or made until it is read.
    fn unread_at(&self, path: &str) -> bool {
        self.unread
            .keys()
            .chain(&self.gone)
            .any(|p| p == path || names::is_under(p, path) || names::is_under(path, p))
    }

    /// The same for a name which differs from one of the path only by case.
    fn unread_clashes(&self, path: &str) -> bool {
        names::ancestors(path).chain([path]).any(|wanted| {
            let key = names::path_key(wanted);
            self.unread.keys().any(|unread| {
                names::ancestors(unread)
                    .chain([unread.as_str()])
                    .any(|p| p != wanted && names::path_key(p) == key)
            })
        })
    }

    /// Refuses a change asked for by a person at a path which the share holds otherwise, or
    /// which would give the folder two names differing only by case.
    fn check_name(&self, path: &str) -> RemoteResult<()> {
        if self.unread_at(path) || self.unread_clashes(path) {
            return Err(RemoteError::Stale);
        }
        if self.live(path).is_none() && self.clashes(path) {
            return Err(refuse(409, code::NAME_TAKEN));
        }
        Ok(())
    }

    /// The deepest first.
    fn delete_tree(&mut self, path: &str, by: &Author) {
        let mut gone: Vec<String> = self
            .entries
            .iter()
            .filter(|(p, e)| e.is_live() && (*p == path || names::is_under(p, path)))
            .map(|(p, _)| p.clone())
            .collect();
        gone.reverse();
        for path in gone {
            self.record(&path, EntryKind::Deleted, None, by.clone());
        }
    }

    /// False: a file is in the way.
    fn make_parents(&mut self, path: &str, by: &Author) -> bool {
        for dir in names::ancestors(path) {
            match self.live(dir) {
                Some(e) if e.kind == EntryKind::Dir => {}
                Some(_) => return false,
                None => {
                    self.record(dir, EntryKind::Dir, None, by.clone());
                }
            }
        }
        true
    }

    fn info(&self, id: &str) -> FolderInfo {
        let files: Vec<&Content> = self
            .entries
            .values()
            .filter(|e| e.kind == EntryKind::File)
            .filter_map(|e| e.content.as_ref())
            .collect();
        FolderInfo {
            id: id.to_owned(),
            path: self.path.clone(),
            settings: self.settings.clone(),
            status: match &self.waiting {
                Some((counts, token)) => FolderState::NeedsConfirm {
                    counts: *counts,
                    token: token.clone(),
                },
                None => FolderState::Ok,
            },
            files: files.len() as u64,
            bytes: files.iter().map(|c| c.size).sum(),
            conflicts: self.conflicts.len() as u64,
            devices: self.devices(),
            conditions: true,
            apps: if self.apps_unsaid {
                Vec::new()
            } else {
                APPS.map(str::to_owned).to_vec()
            },
        }
    }

    /// False: the content cannot be made current.
    fn put_file(&mut self, path: &str, content: Content, by: Author) -> bool {
        let possible = !self.is_dir(path) && self.make_parents(path, &by);
        if possible {
            let content = current_content(content, None, self.content_at(path));
            self.record(path, EntryKind::File, Some(content), by);
        }
        possible
    }

    /// The files which the folder synchronises.
    fn file_count(&self) -> u64 {
        let excludes = Excludes::of(&self.settings).expect("a checked list");
        self.entries
            .values()
            .filter(|e| e.kind == EntryKind::File && !excludes.is_excluded(&e.path, false))
            .count() as u64
    }

    /// The numbers and the name of the change which what is not read yet makes, if it waits for
    /// a person.
    fn unread_mass_change(&self) -> Option<(MassCounts, String)> {
        let total = self.file_count();
        let (mut changed, mut added, mut deleted) = (0, 0, 0);
        let mut lines = String::new();
        for path in &self.gone {
            if self.live(path).is_some_and(|e| e.kind == EntryKind::File) {
                deleted += 1;
                lines.push_str(&format!("{path}\n"));
            }
        }
        for (path, new) in &self.unread {
            match self.live(path) {
                Some(e) => {
                    let old = e.content.as_ref();
                    changed += u64::from(old.is_some_and(|old| old.hash != new.hash));
                }
                // added since the change began to wait: not part of it
                None if !self.added_with_the_change(path, new) => continue,
                None => added += 1,
            }
            lines.push_str(&format!("{path}\t{}\n", new.hash));
        }
        let counts = MassCounts {
            deleted,
            changed,
            total,
            added,
        };
        rules::empties(total, added, deleted).then(|| (counts, hash::hash_bytes(lines.as_bytes())))
    }

    fn added_with_the_change(&self, path: &str, content: &Content) -> bool {
        self.raised
            .as_ref()
            .is_none_or(|raised| raised.contains(&(path.to_owned(), content.hash.clone())))
    }

    fn read_share(&mut self) {
        self.begin_share();
        let by = author("", Via::Share);
        // the deepest first
        for path in std::mem::take(&mut self.gone).into_iter().rev() {
            if self.live(&path).is_some() {
                self.record(&path, EntryKind::Deleted, None, by.clone());
            }
        }
        for (path, content) in std::mem::take(&mut self.unread) {
            let content = self.over_share(&path, content);
            // written again as it was
            let same = self.live(&path).is_some_and(|e| {
                let data = |c: &Content| (c.hash.clone(), c.executable);
                e.content.as_ref().map(data) == Some(data(&content))
            });
            if !same {
                assert!(
                    self.put_file(&path, content, author("", Via::Share)),
                    "cannot read {path}"
                );
            }
        }
    }

    /// The numbers of the change these operations make, if it waits for a person.
    fn mass_change(&self, ops: &[Op]) -> Option<MassCounts> {
        let total = self.file_count();
        let (mut deleted, mut added, mut changed) = (Vec::new(), Vec::new(), 0);
        for op in ops {
            let live = self.live(op.path()).filter(|e| e.kind == EntryKind::File);
            match (op, live) {
                (Op::Delete { base, .. }, Some(e)) if e.version == *base => {
                    deleted.extend(e.content.as_ref().map(|c| c.hash.as_str()));
                }
                (Op::Put { content, base, .. }, Some(e)) => {
                    let differs = e.content.as_ref().is_some_and(|c| c.hash != content.hash);
                    changed += u64::from(differs && base.as_deref() == Some(e.version.as_str()));
                }
                (Op::Put { content, .. }, None) => added.push(content.hash.as_str()),
                _ => {}
            }
        }
        let empties = rules::empties(total, added.len() as u64, deleted.len() as u64);
        let moves = rules::moves(deleted.iter().copied(), added);
        let counts = MassCounts {
            deleted: moves.iter().filter(|m| m.is_none()).count() as u64,
            changed,
            total,
            added: 0,
        };
        empties.then_some(counts)
    }

    fn revert(
        &mut self,
        change: &str,
        request: &RevertRequest,
        device: &str,
    ) -> RemoteResult<RevertResponse> {
        let at = self.changes.iter().position(|r| r.id == change);
        let at = at.ok_or(RemoteError::NotFound)?;
        let record = &self.changes[at];
        let (target, own) = (record.at_ms, record.items());
        if request.mode == RevertMode::File && request.path.is_none() {
            return Err(refuse(400, code::BAD_REQUEST));
        }
        let items: Vec<Item> = match request.mode {
            // for each path, its state right after the entry
            RevertMode::Point => {
                let mut first: BTreeMap<String, Item> = BTreeMap::new();
                for record in &self.changes[at + 1..] {
                    for (path, item) in &record.items {
                        first.entry(path.clone()).or_insert_with(|| item.clone());
                    }
                }
                first.into_values().collect()
            }
            _ => own,
        };
        let current: BTreeMap<String, Entry> = self
            .entries
            .iter()
            .filter(|(_, e)| e.is_live())
            .map(|(p, e)| (p.clone(), e.clone()))
            .collect();
        let excludes = Excludes::of(&self.settings).expect("a checked list");
        let mode = request.mode;
        let only = request.path.as_deref();
        let plan = history::plan(mode, only, &items, &current, &excludes);
        let mut response = RevertResponse {
            reverted: plan.reverted,
            skipped: plan.skipped,
            failed: 0,
            removed: plan.removed,
            later: plan.later,
        };
        if request.preview {
            return Ok(response);
        }
        let by = author(device, Via::Device);
        let kind = match request.mode {
            RevertMode::Undo => ChangeKind::Undo,
            RevertMode::Point => ChangeKind::Point,
            RevertMode::File => ChangeKind::File,
        };
        self.begin(kind, device, by.clone());
        if let Some(open) = &mut self.open {
            open.target_ms = Some(target);
        }
        for step in plan.steps {
            let done = match step {
                Step::RemoveFile(current) => {
                    let same = self
                        .live(&current.path)
                        .is_some_and(|e| e.version == current.version);
                    let possible = same && !self.unread_at(&current.path);
                    if possible {
                        self.record(&current.path, EntryKind::Deleted, None, by.clone());
                    }
                    possible
                }
                // one which holds something stays
                Step::RemoveDir(current) => {
                    if !self.has_children(&current.path) && !self.unread_at(&current.path) {
                        self.record(&current.path, EntryKind::Deleted, None, by.clone());
                    }
                    true
                }
                Step::MakeDir(path) => {
                    let possible = !self.unread_at(&path)
                        && !(self.live(&path).is_none() && self.clashes(&path))
                        && self.make_parents(&path, &by);
                    if possible && self.live(&path).is_none() {
                        self.record(&path, EntryKind::Dir, None, by.clone());
                    }
                    possible
                }
                Step::Write(path, content) => {
                    self.check_name(&path).is_ok() && self.put_file(&path, content, by.clone())
                }
            };
            response.failed += u64::from(!done);
        }
        response.reverted = response.reverted.saturating_sub(response.failed);
        if request.mode == RevertMode::Undo && response.failed == 0 {
            self.changes[at].reverted = true;
        }
        Ok(response)
    }
}

#[derive(Clone, Default)]
struct State {
    folders: BTreeMap<String, Folder>,
    removed: Vec<String>,
    objects: HashMap<String, Arc<Vec<u8>>>,
    away: bool,
    next_id: u64,
}

impl State {
    fn folder(&mut self, id: &str) -> RemoteResult<&mut Folder> {
        if self.away {
            return Err(RemoteError::Unavailable("away".into()));
        }
        self.folders.get_mut(id).ok_or(RemoteError::FolderNotFound)
    }

    fn written(&mut self, bytes: &[u8]) -> Content {
        let content = Content {
            hash: hash::hash_bytes(bytes),
            size: bytes.len() as u64,
            executable: false,
            mode: None,
            modified_ms: now_ms(),
            edited_ms: Some(now_ms()),
        };
        self.objects
            .insert(content.hash.clone(), Arc::new(bytes.to_vec()));
        content
    }

    /// The content of an operation, if it was uploaded.
    fn content(&self, new: &NewContent) -> Option<Content> {
        let stored = self.objects.get(&new.hash)?;
        (stored.len() as u64 == new.size).then(|| Content {
            hash: new.hash.clone(),
            size: new.size,
            executable: new.executable,
            mode: new.mode,
            modified_ms: new.modified_ms,
            edited_ms: new.edit_age_ms.map(|age| now_ms() - age as i64),
        })
    }

    fn apply(&mut self, id: &str, by: &Author, op: &Op) -> RemoteResult<OpResult> {
        let content = match op {
            Op::Put { content, .. } | Op::Archive { content, .. } => self.content(content),
            _ => None,
        };
        // for a list of lines which is merged: the contents, and what the merge makes
        let objects = is_merged(op.path()).then(|| self.objects.clone());
        let mut made: Option<(String, Arc<Vec<u8>>)> = None;
        let folder = self.folder(id)?;
        let path = op.path();
        let rejected = |code: &str| OpResult::Rejected {
            code: code.to_owned(),
            message: code.to_owned(),
        };
        if names::check_path(path).is_err() {
            return Ok(rejected(code::INVALID_PATH));
        }
        let excludes =
            Excludes::of(&folder.settings).map_err(|_| refuse(400, code::BAD_REQUEST))?;
        if excludes.is_excluded(path, matches!(op, Op::Mkdir { .. })) {
            return Ok(rejected(code::EXCLUDED));
        }
        if matches!(op, Op::Put { .. } | Op::Mkdir { .. })
            && folder.live(path).is_none()
            && folder.clashes(path)
        {
            return Ok(rejected(code::NAME_TAKEN));
        }
        let by = by.clone();
        let entry = folder.entries.get(path).cloned();
        let stale = || OpResult::Stale {
            current: entry.clone().filter(Entry::is_live),
        };
        // what is only kept in the history does not touch the share
        if !matches!(op, Op::Archive { .. })
            && (folder.unread_at(path) || folder.unread_clashes(path))
        {
            return Ok(stale());
        }
        let result = match op {
            Op::Put { base, .. } => {
                let Some(content) = content else {
                    return Ok(OpResult::MissingContent);
                };
                let based_on = base.as_deref().and_then(|base| {
                    folder
                        .history
                        .iter()
                        .find(|(p, v)| p == path && v.version == base)
                        .and_then(|(_, v)| v.content.clone())
                });
                let base_hash = based_on.as_ref().map(|c| c.hash.clone());
                // what the change is based on, where that is not what is current
                let older = based_on
                    .filter(|_| folder.live(path).map(|e| &e.version) != base.as_ref());
                let incoming = rules::Incoming {
                    path,
                    hash: &content.hash,
                    executable: content.executable,
                    mode: content.mode,
                    base: base.as_deref(),
                    base_hash: base_hash.as_deref(),
                    edited_ms: content.edited_ms,
                    merge: is_merged(path),
                };
                let decision =
                    rules::decide_put(folder.settings.conflict, &incoming, folder.current(path));
                let current = || entry.clone().ok_or(refuse(500, "internal"));
                match decision {
                    PutDecision::Unchanged => OpResult::Applied { entry: current()? },
                    PutDecision::Write => {
                        let content =
                            current_content(content, older.as_ref(), folder.content_at(path));
                        if folder.make_parents(path, &by) {
                            OpResult::Applied {
                                entry: folder.record(path, EntryKind::File, Some(content), by),
                            }
                        } else {
                            stale()
                        }
                    }
                    PutDecision::KeepAsConflict => {
                        let known = folder
                            .conflicts
                            .iter()
                            .find(|c| c.path == path && c.content.hash == content.hash);
                        let conflict_id = match known {
                            Some(conflict) => conflict.id.clone(),
                            None => {
                                // also in the history, so that choosing the other loses nothing
                                folder.keep(path, content.clone(), by.clone());
                                let id = format!("c{}", nonce().replace('.', "-"));
                                folder.conflicts.push(Conflict {
                                    id: id.clone(),
                                    path: path.to_owned(),
                                    content,
                                    author: by,
                                    at_ms: now_ms(),
                                    current: None,
                                });
                                id
                            }
                        };
                        OpResult::Conflict {
                            current: current()?,
                            conflict_id,
                        }
                    }
                    PutDecision::KeepInHistory => {
                        folder.keep(path, content, by);
                        OpResult::Superseded {
                            current: current()?,
                        }
                    }
                    PutDecision::Stale => stale(),
                    PutDecision::Merge => {
                        let theirs = current()?;
                        let bytes = |hash: &str| {
                            objects
                                .as_ref()
                                .and_then(|objects| objects.get(hash))
                                .ok_or(refuse(500, "internal"))
                        };
                        let their_hash = theirs
                            .content
                            .as_ref()
                            .map(|c| c.hash.clone())
                            .ok_or(refuse(500, "internal"))?;
                        // without a base, the lines of both
                        let before: &[u8] = match base_hash.as_deref() {
                            Some(hash) => bytes(hash)?,
                            None => b"",
                        };
                        let merged = lines::three_way(
                            before,
                            bytes(&their_hash)?,
                            bytes(&content.hash)?,
                        );
                        let kept = folder.keep(path, content.clone(), by.clone());
                        let hash = hash::hash_bytes(&merged);
                        let current = if hash == their_hash {
                            theirs
                        } else {
                            let merged_content = Content {
                                hash: hash.clone(),
                                size: merged.len() as u64,
                                ..content
                            };
                            let merged_content = current_content(
                                merged_content,
                                older.as_ref(),
                                folder.content_at(path),
                            );
                            made = Some((hash, Arc::new(merged)));
                            folder.record(path, EntryKind::File, Some(merged_content), by)
                        };
                        OpResult::Merged { current, kept }
                    }
                }
            }
            Op::Mkdir { .. } => match rules::decide_mkdir(folder.current(path)) {
                MkdirDecision::Unchanged => OpResult::Applied {
                    entry: entry.ok_or(refuse(500, "internal"))?,
                },
                MkdirDecision::Create if folder.make_parents(path, &by) => OpResult::Applied {
                    entry: folder.record(path, EntryKind::Dir, None, by),
                },
                MkdirDecision::Create | MkdirDecision::Stale => stale(),
            },
            Op::Delete { base, .. } => {
                let has_children = folder.has_children(path);
                match rules::decide_delete(base, folder.current(path), has_children) {
                    DeleteDecision::Unchanged => OpResult::Applied {
                        entry: entry.unwrap_or_else(|| Entry {
                            path: path.to_owned(),
                            kind: EntryKind::Deleted,
                            content: None,
                            version: String::new(),
                            seq: 0,
                            at_ms: now_ms(),
                            author: by,
                        }),
                    },
                    DeleteDecision::Delete => OpResult::Applied {
                        entry: folder.record(path, EntryKind::Deleted, None, by),
                    },
                    DeleteDecision::Stale => stale(),
                }
            }
            Op::Archive { .. } => {
                let Some(content) = content else {
                    return Ok(OpResult::MissingContent);
                };
                folder.keep(path, content, by);
                OpResult::Archived
            }
        };
        if let Some((hash, bytes)) = made {
            self.objects.insert(hash, bytes);
        }
        Ok(result)
    }
}

fn permissions(content: &Content) -> rules::Permissions {
    rules::Permissions {
        executable: content.executable,
        mode: content.mode,
    }
}

/// A content which becomes current over `current`, where `base` is what it was based on if that
/// is older.
fn current_content(
    mut content: Content,
    base: Option<&Content>,
    current: Option<&Content>,
) -> Content {
    let after = rules::written(
        permissions(&content),
        base.map(permissions),
        current.map(permissions),
    );
    content.executable = after.executable;
    content.mode = after.mode;
    // the permissions alone: the content was not edited
    if let Some(current) = current.filter(|c| c.hash == content.hash) {
        content.edited_ms = current.edited_ms;
    }
    content
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    // a scenario which stops a process by a panic must not take the server with it
    state.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
pub struct MemoryServer {
    state: Arc<Mutex<State>>,
}

impl MemoryServer {
    pub fn new() -> Self {
        Self {
            state: Arc::default(),
        }
    }

    pub fn connect(&self, device: &str) -> MemoryRemote {
        MemoryRemote {
            state: self.state.clone(),
            device: device.to_owned(),
        }
    }

    /// A device of the folder whose app is of before the conditions; false: it is updated.
    pub fn set_outdated(&self, folder: &str, device: &str, outdated: bool) {
        let said = Reported {
            report: DeviceReport {
                name: device.to_owned(),
                mobile: true,
                seq: 0,
                syncing: false,
                paused: false,
            },
            at_ms: now_ms(),
            synced_ms: None,
            outdated,
        };
        let mut state = lock(&self.state);
        let folder = state.folder(folder).expect("folder");
        folder.devices.insert(device.to_owned(), said);
    }

    pub fn share_write_unnoticed(&self, folder: &str, path: &str, bytes: &[u8]) {
        let mut state = lock(&self.state);
        let content = state.written(bytes);
        let folder = state.folder(folder).expect("folder");
        for there in names::ancestors(path).chain([path]) {
            folder.gone.remove(there);
        }
        folder.unread.insert(path.to_owned(), content);
    }

    pub fn share_delete_unnoticed(&self, folder: &str, path: &str) {
        let mut state = lock(&self.state);
        let folder = state.folder(folder).expect("folder");
        folder
            .unread
            .retain(|p, _| p != path && !names::is_under(p, path));
        let gone: Vec<String> = folder
            .entries
            .iter()
            .filter(|(p, e)| e.is_live() && (*p == path || names::is_under(p, path)))
            .map(|(p, _)| p.clone())
            .collect();
        folder.gone.extend(gone);
    }

    pub fn share_notice(&self, folder: &str) {
        let mut state = lock(&self.state);
        let folder = state.folder(folder).expect("folder");
        folder.waiting = folder.unread_mass_change();
        if folder.waiting.is_none() {
            folder.raised = None;
            folder.read_share();
        } else if folder.raised.is_none() {
            let added = folder
                .unread
                .iter()
                .filter(|(path, _)| folder.live(path).is_none())
                .map(|(path, c)| (path.clone(), c.hash.clone()))
                .collect();
            folder.raised = Some(added);
        }
    }

    pub fn share_write(&self, folder: &str, path: &str, bytes: &[u8]) {
        let mut state = lock(&self.state);
        let content = state.written(bytes);
        let folder = state.folder(folder).expect("folder");
        let by = author("", Via::Share);
        folder.begin_share();
        // over SMB, this write replaces whatever was written there before
        folder
            .unread
            .retain(|p, _| p != path && !names::is_under(p, path) && !names::is_under(path, p));
        for there in names::ancestors(path).chain([path]) {
            folder.gone.remove(there);
        }
        let content = folder.over_share(path, content);
        // as over SMB: what is in the way is removed first
        for dir in names::ancestors(path) {
            if folder.live(dir).is_some_and(|e| e.kind == EntryKind::File) {
                folder.delete_tree(dir, &by);
            }
        }
        if folder.is_dir(path) {
            folder.delete_tree(path, &by);
        }
        assert!(folder.put_file(path, content, by), "cannot write {path}");
    }

    pub fn share_delete(&self, folder: &str, path: &str) {
        let mut state = lock(&self.state);
        let folder = state.folder(folder).expect("folder");
        folder
            .unread
            .retain(|p, _| p != path && !names::is_under(p, path));
        folder.begin_share();
        folder.delete_tree(path, &author("", Via::Share));
    }

    pub fn age_history(&self, folder: &str, by_ms: i64) {
        let mut state = lock(&self.state);
        let folder = state.folder(folder).expect("folder");
        for record in &mut folder.changes {
            record.at_ms -= by_ms;
        }
    }

    pub fn snapshot(&self) -> Box<dyn Any> {
        Box::new(lock(&self.state).clone())
    }

    pub fn restore(&self, snapshot: Box<dyn Any>) {
        let old = snapshot.downcast::<State>().expect("a snapshot");
        let mut state = lock(&self.state);
        // the files on the share are not part of the database
        let mut objects = std::mem::take(&mut state.objects);
        *state = *old;
        objects.extend(std::mem::take(&mut state.objects));
        state.objects = objects;
    }

    pub fn set_storage(&self, available: bool) {
        lock(&self.state).away = !available;
    }

    /// Whether the server is one of before it said the apps of 「アプリの設定」 whose files it takes.
    pub fn set_apps_unsaid(&self, folder: &str, unsaid: bool) {
        if let Some(folder) = lock(&self.state).folders.get_mut(folder) {
            folder.apps_unsaid = unsaid;
        }
    }
}

pub struct MemoryRemote {
    state: Arc<Mutex<State>>,
    device: String,
}

impl Remote for MemoryRemote {
    fn folders(&self) -> RemoteResult<Vec<FolderInfo>> {
        let state = lock(&self.state);
        Ok(state.folders.iter().map(|(id, f)| f.info(id)).collect())
    }

    fn create_folder(&self, request: &CreateFolder) -> RemoteResult<FolderInfo> {
        if names::check_path(&request.path).is_err() {
            return Err(refuse(400, code::INVALID_PATH));
        }
        check_settings(&request.settings)?;
        let settings = settings_of(None, &request.settings);
        let mut state = lock(&self.state);
        if let Some((id, f)) = state.folders.iter().find(|(_, f)| f.path == request.path) {
            return Ok(f.info(id));
        }
        let overlaps = state.folders.values().any(|f| {
            names::is_under(&f.path, &request.path) || names::is_under(&request.path, &f.path)
        });
        if overlaps {
            return Err(refuse(409, code::FOLDER_OVERLAP));
        }
        state.next_id += 1;
        let id = format!("f{}", state.next_id);
        let folder = Folder {
            path: request.path.clone(),
            settings,
            entries: BTreeMap::new(),
            nonces: vec![nonce()],
            history: Vec::new(),
            conflicts: Vec::new(),
            changes: Vec::new(),
            open: None,
            makers: BTreeMap::new(),
            devices: BTreeMap::new(),
            unread: BTreeMap::new(),
            gone: BTreeSet::new(),
            waiting: None,
            raised: None,
            apps_unsaid: false,
            journals: BTreeMap::new(),
        };
        let info = folder.info(&id);
        state.folders.insert(id, folder);
        Ok(info)
    }

    fn update_folder(&self, id: &str, request: &UpdateFolder) -> RemoteResult<FolderInfo> {
        check_settings(&request.settings)?;
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        if let Some(base) = &request.base {
            if *base != patterns(&folder.settings) {
                return Err(RemoteError::Stale);
            }
        }
        folder.settings = settings_of(Some(&folder.settings), &request.settings);
        Ok(folder.info(id))
    }

    fn removed_folders(&self) -> RemoteResult<Vec<String>> {
        Ok(lock(&self.state).removed.clone())
    }

    fn delete_folder(&self, id: &str) -> RemoteResult<()> {
        let mut state = lock(&self.state);
        state
            .folders
            .remove(id)
            .ok_or(RemoteError::FolderNotFound)?;
        state.removed.push(id.to_owned());
        Ok(())
    }

    fn changes(&self, id: &str, query: &ChangesQuery) -> RemoteResult<ChangesResponse> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        let head = folder.head();
        let info = folder.info(id);
        let known = match (query.head_seq, &query.head_nonce) {
            (Some(seq), Some(nonce)) => folder.nonces.get(seq as usize) == Some(nonce),
            _ => true,
        };
        if !known {
            return Ok(ChangesResponse {
                folder: info,
                reset: true,
                changes: Vec::new(),
                next: 0,
                more: false,
                head,
            });
        }
        let mut changes: Vec<Entry> = folder
            .entries
            .values()
            .filter(|e| e.seq > query.since)
            .cloned()
            .collect();
        changes.sort_by_key(|e| e.seq);
        let more = changes.len() > PAGE;
        changes.truncate(PAGE);
        let next = match changes.last() {
            Some(last) if more => last.seq,
            _ => head.seq,
        };
        Ok(ChangesResponse {
            folder: info,
            reset: false,
            changes,
            next,
            more,
            head,
        })
    }

    fn missing_content(&self, id: &str, hashes: &[String]) -> RemoteResult<Vec<String>> {
        let mut state = lock(&self.state);
        state.folder(id)?;
        Ok(hashes
            .iter()
            .filter(|h| !state.objects.contains_key(*h))
            .cloned()
            .collect())
    }

    fn upload(
        &self,
        id: &str,
        expected: &str,
        size: u64,
        mut content: Box<dyn Read + Send>,
    ) -> RemoteResult<()> {
        let mut bytes = Vec::new();
        content
            .read_to_end(&mut bytes)
            .map_err(|e| RemoteError::Offline(e.to_string()))?;
        if bytes.len() as u64 != size || hash::hash_bytes(&bytes) != expected {
            return Err(RemoteError::HashMismatch);
        }
        let mut state = lock(&self.state);
        state.folder(id)?;
        state.objects.insert(expected.to_owned(), Arc::new(bytes));
        Ok(())
    }

    fn download(&self, id: &str, hash: &str, into: &mut dyn Write) -> RemoteResult<()> {
        let bytes = {
            let mut state = lock(&self.state);
            state.folder(id)?;
            let stored = state.objects.get(hash).cloned();
            stored.ok_or(RemoteError::NotFound)?
        };
        into.write_all(&bytes)
            .map_err(|e| RemoteError::Offline(e.to_string()))
    }

    fn commit(&self, id: &str, request: &CommitRequest) -> RemoteResult<CommitResponse> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        if !request.allow_mass_change {
            if let Some(counts) = folder.mass_change(&request.ops) {
                return Ok(CommitResponse {
                    results: Vec::new(),
                    refused: Some(counts),
                    head: folder.head(),
                });
            }
        }
        let by = Author {
            device_id: self.device.clone(),
            ..author(&request.device, Via::Device)
        };
        folder.begin(ChangeKind::Sync, &self.device, by.clone());
        let results = request
            .ops
            .iter()
            .map(|op| state.apply(id, &by, op))
            .collect::<RemoteResult<Vec<_>>>()?;
        Ok(CommitResponse {
            results,
            refused: None,
            head: state.folder(id)?.head(),
        })
    }

    fn conflicts(&self, id: &str) -> RemoteResult<Vec<Conflict>> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        Ok(folder
            .conflicts
            .iter()
            .map(|c| Conflict {
                current: folder.live(&c.path).cloned(),
                ..c.clone()
            })
            .collect())
    }

    fn resolve(&self, id: &str, conflict: &str, request: &ResolveRequest) -> RemoteResult<()> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        let at = folder
            .conflicts
            .iter()
            .position(|c| c.id == conflict)
            .ok_or(RemoteError::NotFound)?;
        let chosen = folder.conflicts[at].clone();
        let current = folder.live(&chosen.path).map(|e| e.version.clone());
        if current != request.current_version {
            return Err(RemoteError::Stale);
        }
        let by = author(&self.device, Via::Device);
        folder.begin(ChangeKind::Resolve, &self.device, by.clone());
        match request.choice {
            Choice::Current => {}
            Choice::Conflict => {
                folder.check_name(&chosen.path)?;
                if !folder.put_file(&chosen.path, chosen.content, by) {
                    return Err(RemoteError::Stale);
                }
            }
            Choice::Both => {
                let parent = names::parent(&chosen.path);
                // Checked first: no name in a folder which is spelled otherwise is free, so
                // the search below would find none.
                if parent.is_some_and(|parent| folder.clashes(parent)) {
                    return Err(refuse(409, code::NAME_TAKEN));
                }
                let name = names::file_name(&chosen.path);
                let copy = (1..1000)
                    .map(|n| {
                        let copy = names::conflict_name(name, &chosen.author.device, "kept", n);
                        names::join(parent, &copy)
                    })
                    .find(|p| {
                        folder.live(p).is_none()
                            && !folder.clashes(p)
                            && !folder.unread_at(p)
                            && !folder.unread_clashes(p)
                    })
                    .ok_or(RemoteError::Stale)?;
                if !folder.put_file(&copy, chosen.content, by) {
                    return Err(RemoteError::Stale);
                }
            }
        }
        folder.conflicts.remove(at);
        Ok(())
    }

    fn versions(&self, id: &str, path: &str) -> RemoteResult<Vec<Version>> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        let current = folder.entries.get(path).map(|e| e.version.clone());
        Ok(folder
            .history
            .iter()
            .rev()
            .filter(|(p, _)| p == path)
            .map(|(_, v)| Version {
                current: Some(&v.version) == current.as_ref(),
                ..v.clone()
            })
            .collect())
    }

    fn versions_page(
        &self,
        id: &str,
        path: &str,
        before: Option<&str>,
    ) -> RemoteResult<VersionList> {
        let all = self.versions(id, path)?;
        let from = match before {
            None => 0,
            Some(before) => {
                let at = all.iter().position(|v| v.version == before);
                at.ok_or(RemoteError::NotFound)? + 1
            }
        };
        let versions: Vec<Version> = all[from..].iter().take(VERSION_PAGE).cloned().collect();
        let more = from + versions.len() < all.len();
        let next = versions.last().filter(|_| more).map(|v| v.version.clone());
        Ok(VersionList { versions, next })
    }

    fn share_summary(&self, path: &str) -> RemoteResult<ShareSummary> {
        if names::check_path(path).is_err() {
            return Err(refuse(400, code::INVALID_PATH));
        }
        let state = lock(&self.state);
        // The share of this server holds the registered folders only.
        let found = state.folders.iter().find(|(_, f)| f.path == path);
        Ok(found.map_or_else(ShareSummary::default, |(id, folder)| {
            let info = folder.info(id);
            ShareSummary {
                exists: true,
                files: info.files,
                bytes: info.bytes,
                folder: Some(info),
            }
        }))
    }

    fn restore(&self, id: &str, request: &RestoreRequest) -> RemoteResult<Entry> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        if folder.live(&request.path).map(|e| &e.version) != request.current_version.as_ref() {
            return Err(RemoteError::Stale);
        }
        let content = folder
            .history
            .iter()
            .find(|(p, v)| *p == request.path && v.version == request.version)
            .and_then(|(_, v)| v.content.clone())
            .ok_or(RemoteError::NotFound)?;
        folder.check_name(&request.path)?;
        let by = author(&self.device, Via::Device);
        folder.begin(ChangeKind::Version, &self.device, by.clone());
        if !folder.put_file(&request.path, content, by) {
            return Err(RemoteError::Stale);
        }
        folder
            .live(&request.path)
            .cloned()
            .ok_or(RemoteError::Stale)
    }

    fn pending(&self, id: &str, request: &PendingRequest) -> RemoteResult<()> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        if folder
            .waiting
            .as_ref()
            .is_none_or(|(_, token)| *token != request.token)
        {
            return Err(RemoteError::Stale);
        }
        match request.action {
            PendingAction::Apply => folder.read_share(),
            // The share becomes as the index says. What was written there goes into the
            // history first. Files added since the change began to wait are taken in.
            PendingAction::Restore => {
                folder.begin_share();
                folder.gone.clear();
                for (path, content) in std::mem::take(&mut folder.unread) {
                    let by = author("", Via::Share);
                    if folder.live(&path).is_some() {
                        folder.keep(&path, content, by);
                    } else if folder.added_with_the_change(&path, &content) {
                        folder.keep(&path, content, by.clone());
                        folder.record(&path, EntryKind::Deleted, None, by);
                    } else {
                        assert!(folder.put_file(&path, content, by), "cannot read {path}");
                    }
                }
            }
        }
        folder.waiting = None;
        folder.raised = None;
        Ok(())
    }

    fn share_entries(&self, path: &str) -> RemoteResult<Vec<ShareEntry>> {
        if !path.is_empty() && names::check_path(path).is_err() {
            return Err(refuse(400, code::INVALID_PATH));
        }
        let state = lock(&self.state);
        let mut found: BTreeMap<String, ShareEntry> = BTreeMap::new();
        let mut add = |full: &str, dir: bool, size: u64, modified_ms: i64| {
            if names::parent(full).unwrap_or_default() == path {
                let name = names::file_name(full).to_owned();
                let entry = ShareEntry {
                    name: name.clone(),
                    dir,
                    size,
                    modified_ms,
                };
                found.insert(name, entry);
            }
        };
        // The share of this server holds the registered folders only.
        for folder in state.folders.values() {
            for dir in names::ancestors(&folder.path).chain([folder.path.as_str()]) {
                add(dir, true, 0, 0);
            }
            for entry in folder.entries.values().filter(|e| e.is_live()) {
                let full = names::join(Some(folder.path.as_str()), &entry.path);
                let content = entry.content.as_ref();
                add(
                    &full,
                    entry.kind == EntryKind::Dir,
                    content.map_or(0, |c| c.size),
                    content.map_or(entry.at_ms, |c| c.modified_ms),
                );
            }
        }
        let mut entries: Vec<ShareEntry> = found.into_values().collect();
        entries.sort_by_key(|e| !e.dir);
        Ok(entries)
    }

    fn history(&self, id: &str, before: Option<&str>) -> RemoteResult<ChangeList> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        let all: Vec<Change> = folder
            .changes
            .iter()
            .rev()
            .filter_map(Record::change)
            .collect();
        let from = match before {
            None => 0,
            Some(before) => {
                let at = all.iter().position(|c| c.id == before);
                at.ok_or(RemoteError::NotFound)? + 1
            }
        };
        let changes: Vec<Change> = all[from..].iter().take(HISTORY_PAGE).cloned().collect();
        let more = from + changes.len() < all.len();
        let next = changes.last().filter(|_| more).map(|c| c.id.clone());
        Ok(ChangeList { changes, next })
    }

    fn change(&self, id: &str, change: &str, after: Option<&str>) -> RemoteResult<ChangeDetail> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        let record = folder.record_of(change).ok_or(RemoteError::NotFound)?;
        let change = record.change().ok_or(RemoteError::NotFound)?;
        let mut files = history::files(&record.items());
        files.retain(|f| after.is_none_or(|after| f.path.as_str() > after));
        let more = files.len() > FILES_PAGE;
        files.truncate(FILES_PAGE);
        let next = files.last().filter(|_| more).map(|f| f.path.clone());
        Ok(ChangeDetail {
            change,
            files,
            next,
        })
    }

    fn revert_change(
        &self,
        id: &str,
        change: &str,
        request: &RevertRequest,
    ) -> RemoteResult<RevertResponse> {
        let mut state = lock(&self.state);
        state.folder(id)?.revert(change, request, &self.device)
    }

    fn journal(&self, id: &str, query: &JournalQuery) -> RemoteResult<JournalPart> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        if !JOURNALS.contains(&query.path.as_str()) {
            return Err(refuse(400, code::INVALID_PATH));
        }
        let journal = folder
            .journals
            .get(&query.path)
            .map_or(&[][..], Vec::as_slice);
        let from = lines::resume(journal, query.from, &query.last);
        Ok(JournalPart {
            from,
            bytes: journal[from as usize..].to_vec(),
        })
    }

    fn append_journal(
        &self,
        id: &str,
        query: &JournalQuery,
        lines: Vec<u8>,
    ) -> RemoteResult<JournalPart> {
        if JOURNALS.contains(&query.path.as_str()) {
            let mut state = lock(&self.state);
            let journal = state
                .folder(id)?
                .journals
                .entry(query.path.clone())
                .or_default();
            let added = lines::missing(journal, &lines);
            journal.extend_from_slice(&added);
        }
        self.journal(id, query)
    }

    fn report_device(&self, id: &str, report: &DeviceReport) -> RemoteResult<()> {
        let mut state = lock(&self.state);
        let folder = state.folder(id)?;
        let done =
            !report.paused && !report.syncing && folder.pending_of(&self.device, report.seq) == 0;
        let before = folder.devices.get(&self.device);
        let said = Reported {
            report: report.clone(),
            at_ms: now_ms(),
            synced_ms: match before {
                _ if done => Some(now_ms()),
                before => before.and_then(|b| b.synced_ms),
            },
            outdated: false,
        };
        folder.devices.insert(self.device.clone(), said);
        Ok(())
    }

    fn leave_folder(&self, id: &str) -> RemoteResult<()> {
        let mut state = lock(&self.state);
        state.folder(id)?.devices.remove(&self.device);
        Ok(())
    }

    fn device_id(&self) -> String {
        self.device.clone()
    }
}
