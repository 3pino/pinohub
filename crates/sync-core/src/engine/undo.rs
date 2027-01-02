//! What an "undo" has to do is written down first, and finished by the cycles which follow: until a
//! path is done, nothing of it is sent or applied.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pinohub_sync_protocol::api::{
    CommitRequest, NewContent, Op, OpResult, PendingAction, PendingRequest,
};
use pinohub_sync_protocol::{ConflictPolicy, Entry, EntryKind};

use super::mass::Key;
use super::{Direction, Engine, EngineError, Look, ServerSide, Stop, SyncReport, Wanted};
use crate::db::{BaseEntry, DbError};
use crate::permissions;
use crate::plan::{base_of, FilePermissions};
use crate::scan::{Found, Problem, ProblemKind};

struct LocalFile {
    hash: String,
    size: u64,
    mode: Option<u32>,
    modified_ms: i64,
}

impl LocalFile {
    fn content(&self, executable: bool, mode: Option<u32>) -> NewContent {
        NewContent {
            hash: self.hash.clone(),
            size: self.size,
            executable,
            mode,
            modified_ms: self.modified_ms,
            edit_age_ms: None,
        }
    }
}

impl Engine {
    /// The contents which it replaces are kept in the server's history.
    pub fn revert(&mut self, token: &str) -> Result<SyncReport, EngineError> {
        let pending = self.take_pending(token)?;
        if pending.change.direction == Direction::Share {
            self.remote.pending(
                &self.config.folder_id,
                &PendingRequest {
                    action: PendingAction::Restore,
                    token: token.to_owned(),
                },
            )?;
            self.db.remove_meta("pending")?;
        } else {
            self.db
                .start_undo(pending.keys.iter().map(|k| (k.path.as_str(), k)))?;
        }
        self.sync_once()
    }

    pub(super) fn undo_left(&self) -> Result<bool, DbError> {
        Ok(!self.db.undo::<Key>()?.is_empty())
    }

    /// Returns the paths which stay to be done.
    pub(super) fn finish_undo(
        &self,
        server: &ServerSide,
        report: &mut SyncReport,
    ) -> Result<BTreeSet<String>, Stop> {
        let look = self.look(server)?;
        let mut items: BTreeMap<String, Key> = self.db.undo()?;
        let mut left = self.forget_removed(&items, &look, server)?;
        items.retain(|_, key| !key.deleted);
        for (path, key) in items {
            self.check_interrupt()?;
            self.check_folder()?;
            // what is excluded since is not followed any more
            let done = server.excludes.is_excluded(&path, false)
                || self.undo_change(&path, &key, &look, server, report)?;
            if done {
                self.db.remove_undo(&path)?;
            } else {
                left.insert(path);
            }
        }
        Ok(left)
    }

    /// Deletions are undone by dropping the records: without one, the comparison takes what a side
    /// still has as new, and deletes nothing. Returns the paths which stay to be done.
    fn forget_removed(
        &self,
        items: &BTreeMap<String, Key>,
        look: &Look,
        server: &ServerSide,
    ) -> Result<BTreeSet<String>, DbError> {
        let mut left = BTreeSet::new();
        let removed: Vec<&Key> = items.values().filter(|k| k.deleted).collect();
        let Some(direction) = removed.first().map(|k| k.direction) else {
            return Ok(left);
        };
        self.db.batch(|db| {
            for key in &removed {
                let own = direction == Direction::Outgoing;
                // being written: whether it is there again is not known yet
                if own && look.scan.unknown.contains(&key.path) {
                    left.insert(key.path.clone());
                    continue;
                }
                // A file made there since it was shown is a new change on the record.
                let made =
                    own && matches!(look.scan.files.get(&key.path), Some(Found::File { .. }));
                if !made {
                    db.remove_base(&key.path)?;
                }
                db.remove_undo(&key.path)?;
            }
            for (path, base) in &look.base {
                let gone = match direction {
                    Direction::Outgoing => !look.scan.files.contains_key(path),
                    _ => server.entries.get(path).is_none_or(|e| !e.is_live()),
                };
                if base.dir && gone {
                    db.remove_base(path)?;
                }
            }
            Ok(())
        })?;
        Ok(left)
    }

    /// False: it stays to be done.
    fn undo_change(
        &self,
        path: &str,
        key: &Key,
        look: &Look,
        server: &ServerSide,
        report: &mut SyncReport,
    ) -> Result<bool, Stop> {
        // being written, or unreadable
        if look.scan.is_unknown(path) {
            return Ok(false);
        }
        let local = match look.scan.files.get(path) {
            Some(Found::File {
                hash,
                size,
                mode,
                modified_ms,
            }) => Some(LocalFile {
                hash: hash.clone(),
                size: *size,
                mode: *mode,
                modified_ms: *modified_ms,
            }),
            // A folder took its place: without a record, the comparison keeps both.
            Some(Found::Dir) => {
                self.db.remove_base(path)?;
                return Ok(true);
            }
            None => None,
        };
        let known = look.base.get(path).filter(|b| !b.dir);
        if key.direction == Direction::Outgoing {
            // Edited since it was shown: that was not asked to be undone. It stays, and the
            // comparison takes it as a new change.
            if local.as_ref().is_some_and(|l| l.hash != key.hash) {
                return Ok(true);
            }
            self.discard_change(path, known, local, server, report)
        } else {
            self.keep_own(path, key, known, local, server, report)
        }
    }

    /// "Undo" of this device's own change: what is there goes into the history, and the content
    /// which both sides had comes back (where there is no record of one, the server's). The
    /// comparison follows the server from there.
    fn discard_change(
        &self,
        path: &str,
        known: Option<&BaseEntry>,
        local: Option<LocalFile>,
        server: &ServerSide,
        report: &mut SyncReport,
    ) -> Result<bool, Stop> {
        let Some(local) = local else {
            // removed meanwhile: the server's file is received again
            self.db.remove_base(path)?;
            return Ok(true);
        };
        let current = server
            .entries
            .get(path)
            .filter(|e| e.kind == EntryKind::File);
        let (hash, executable) = match (known, current.and_then(|e| e.content.as_ref())) {
            (Some(known), _) => (known.hash.clone(), known.executable),
            (None, Some(content)) => (content.hash.clone(), content.executable),
            (None, None) => return Ok(true),
        };
        let local_executable = local.mode.map_or(executable, permissions::executes);
        if local.hash == hash && local_executable == executable {
            return Ok(true);
        }
        if !self.send_content(path, &local, report)? {
            return Ok(false);
        }
        let archive = Op::Archive {
            path: path.to_owned(),
            content: local.content(local_executable, local.mode),
        };
        if !matches!(self.commit_one(archive, report)?, OpResult::Archived) {
            return Ok(false);
        }
        let entry = match known {
            None => current.cloned(),
            Some(known) => self
                .entry_with(path, &known.hash, server)?
                .map(|mut entry| {
                    // the record stays as it is
                    entry.version.clone_from(&known.version);
                    if let Some(content) = &mut entry.content {
                        content.executable = known.executable;
                        content.mode = known.mode.or(content.mode);
                    }
                    entry
                }),
        };
        let Some(entry) = entry else {
            let message = "the server does not have the content to bring back";
            report.problems.push(Problem {
                path: path.to_owned(),
                kind: ProblemKind::Failed(message.into()),
            });
            return Ok(false);
        };
        let wanted = Wanted {
            path: path.to_owned(),
            entry,
            expected: Some(local.hash),
            local: local.mode.map(|mode| FilePermissions { mode, mine: 0 }),
        };
        self.receive(&wanted, &mut HashMap::new(), report)
    }

    /// "Undo" of a change which arrived: this device's content becomes current again. The server
    /// keeps the other one in its history.
    fn keep_own(
        &self,
        path: &str,
        key: &Key,
        known: Option<&BaseEntry>,
        local: Option<LocalFile>,
        server: &ServerSide,
        report: &mut SyncReport,
    ) -> Result<bool, Stop> {
        let current = server.entries.get(path).filter(|e| e.is_live());
        if current.is_some_and(|e| e.kind != EntryKind::File) {
            // a folder is there now: without a record, both are kept
            self.db.remove_base(path)?;
            return Ok(true);
        }
        let there_now = current.and_then(|e| e.content.as_ref());
        let content = match &local {
            Some(local) => {
                let executable = local.mode.map(permissions::executes).unwrap_or_else(|| {
                    match known {
                        Some(b) => b.executable,
                        None => there_now.is_some_and(|c| c.executable),
                    }
                });
                let says = there_now.is_some_and(|c| c.mode.is_some());
                local.content(executable, local.mode.filter(|_| says))
            }
            // Removed here meanwhile: what this device had becomes current, and the removal is
            // sent after it.
            None => {
                let Some(known) = known else {
                    return Ok(true);
                };
                let had = self
                    .entry_with(path, &known.hash, server)?
                    .and_then(|e| e.content);
                let Some(had) = had else {
                    return Ok(true);
                };
                NewContent {
                    hash: had.hash,
                    size: had.size,
                    executable: known.executable,
                    mode: None,
                    modified_ms: had.modified_ms,
                    edit_age_ms: None,
                }
            }
        };
        let is_current = |e: &&Entry| {
            e.content.as_ref().is_some_and(|c| {
                c.hash == content.hash
                    && c.executable == content.executable
                    && content.mode.is_none_or(|mode| c.mode == Some(mode))
            })
        };
        let mode = local.as_ref().and_then(|l| l.mode);
        let recorded = |entry: &Entry| {
            let mut base = base_of(entry);
            base.mode = mode;
            base
        };
        if let Some(current) = current.filter(is_current) {
            self.record(path, recorded(current))?;
            return Ok(true);
        }
        if let Some(local) = &local {
            if !self.send_content(path, local, report)? {
                return Ok(false);
            }
        }
        // what was changed here is laid over the current one, and sent next
        let laid_over = mode.map(|mode| FilePermissions {
            mode,
            mine: permissions::changed_here(mode, known),
        });
        let there = local.map(|l| l.hash);
        // Changed since it was shown: under "latest" a put would replace that unseen. So the
        // current content stays, and this one goes into the history.
        let moved = current.filter(|e| key.version.as_ref() != Some(&e.version));
        let latest = server.folder.settings.conflict == ConflictPolicy::Latest;
        if let Some(current) = moved.filter(|_| latest) {
            let archive = Op::Archive {
                path: path.to_owned(),
                content,
            };
            if !matches!(self.commit_one(archive, report)?, OpResult::Archived) {
                return Ok(false);
            }
            let wanted = Wanted {
                path: path.to_owned(),
                entry: current.clone(),
                expected: there,
                local: laid_over,
            };
            return self.receive(&wanted, &mut HashMap::new(), report);
        }
        // Otherwise the server makes a conflict of the two, as the shown version is the base.
        let put = Op::Put {
            path: path.to_owned(),
            content,
            base: key.version.clone(),
        };
        let (current, conflict) = match self.commit_one(put, report)? {
            OpResult::Applied { entry } => {
                self.record(path, recorded(&entry))?;
                return Ok(true);
            }
            OpResult::Conflict { current, .. } => (current, true),
            OpResult::Superseded { current } | OpResult::Merged { current, .. } => (current, false),
            OpResult::Rejected { code, message } => {
                report.problems.push(Problem {
                    path: path.to_owned(),
                    kind: ProblemKind::Rejected(format!("{code}: {message}")),
                });
                return Ok(false);
            }
            _ => return Ok(false),
        };
        report.new_conflicts += u32::from(conflict);
        let wanted = Wanted {
            path: path.to_owned(),
            entry: current,
            expected: there,
            local: laid_over,
        };
        self.receive(&wanted, &mut HashMap::new(), report)
    }

    fn commit_one(&self, op: Op, report: &mut SyncReport) -> Result<OpResult, Stop> {
        let path = op.path().to_owned();
        let request = CommitRequest {
            device: self.config.device.clone(),
            ops: vec![op],
            allow_mass_change: true,
        };
        let response = self.remote.commit(&self.config.folder_id, &request)?;
        let result = response
            .results
            .into_iter()
            .next()
            .unwrap_or(OpResult::Unknown);
        if let OpResult::Failed { reason, .. } = &result {
            let kind = ProblemKind::Server(*reason);
            report.problems.push(Problem { path, kind });
        }
        Ok(result)
    }

    /// False: not in this cycle.
    fn send_content(
        &self,
        path: &str,
        local: &LocalFile,
        report: &mut SyncReport,
    ) -> Result<bool, Stop> {
        let file = (path, local.hash.as_str(), local.size);
        Ok(self.upload([file].into_iter(), report)?.is_empty())
    }

    fn entry_with(
        &self,
        path: &str,
        hash: &str,
        server: &ServerSide,
    ) -> Result<Option<Entry>, Stop> {
        let current = server.entries.get(path);
        if let Some(entry) = current.filter(|e| e.content.as_ref().is_some_and(|c| c.hash == hash))
        {
            return Ok(Some(entry.clone()));
        }
        let versions = self.remote.versions(&self.config.folder_id, path)?;
        Ok(versions
            .into_iter()
            .find(|v| v.content.as_ref().is_some_and(|c| c.hash == hash))
            .map(|v| Entry {
                path: path.to_owned(),
                kind: EntryKind::File,
                content: v.content,
                version: v.version,
                seq: 0,
                at_ms: v.at_ms,
                author: v.author,
            }))
    }
}
