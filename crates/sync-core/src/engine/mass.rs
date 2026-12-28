//! What a cycle would remove or replace, and whether a person has to confirm it first: only a
//! change which would leave the folder without a file, and what an earlier state of the server
//! would replace. However many files change otherwise, the history brings them back.

use std::collections::BTreeSet;

use pinohub_sync_protocol::{app_settings, hash, rules, MassCounts};
use serde::{Deserialize, Serialize};

use super::{Direction, Engine, Look, MassChange, Pending, ServerSide, Status, Stop};
use crate::db::DbError;
use crate::plan::Action;
use crate::scan::Found;

/// One path of a waiting change, as it was shown. An approval covers exactly this: another content,
/// or another state on the server, is asked about again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Key {
    pub direction: Direction,
    pub deleted: bool,
    pub path: String,
    /// The hash of the content which takes the path, or of the one which goes.
    pub hash: String,
    /// The server's version of what arrives.
    pub version: Option<String>,
}

/// What a plan removes or replaces.
pub(super) struct Destructive {
    /// Without moves: what is shown, and what "undo" brings back.
    pub keys: BTreeSet<Key>,
    /// With the old paths of moves.
    pub all: BTreeSet<Key>,
    pub counts: MassCounts,
    /// Whether no file is left.
    pub empties: bool,
}

/// `joining`: no cycle has been completed with what the server has now.
pub(super) fn destructive(
    direction: Direction,
    look: &Look,
    server: &ServerSide,
    joining: bool,
) -> Destructive {
    let mut deleted: Vec<(&str, &str)> = Vec::new();
    let mut added: Vec<&str> = Vec::new();
    // (path, the content which takes it, the server's version of that)
    let mut changed: Vec<(&str, &str, Option<&str>)> = Vec::new();
    let mut new_files = 0u64;
    // something is replaced which was never the same on both sides
    let mut unbased = false;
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
            (_, Action::Put { path, .. }) => {
                let Some(Found::File { hash, .. }) = look.scan.files.get(path) else {
                    continue;
                };
                // The server's other file where this one is based on nothing: one of the two
                // takes the other's place. While the device joins that is counted as what
                // arrives, afterwards as what it sends.
                let other = server
                    .entries
                    .get(path)
                    .and_then(|e| e.content.as_ref().map(|c| (e, c)))
                    .filter(|(_, c)| c.hash != *hash);
                match (direction, files(path), other) {
                    (Direction::Outgoing, Some(known), _) if known.hash != *hash => {
                        changed.push((path, hash, None));
                    }
                    (Direction::Outgoing, None, None) => added.push(hash),
                    (Direction::Outgoing, None, Some(_)) if !joining => {
                        changed.push((path, hash, None));
                        unbased = true;
                    }
                    (Direction::Incoming, None, Some((entry, content))) if joining => {
                        changed.push((path, &content.hash, Some(&entry.version)));
                        unbased = true;
                    }
                    _ => {}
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
                    Some(old) if *old != content.hash => {
                        changed.push((path, &content.hash, Some(&entry.version)));
                    }
                    Some(_) => {}
                }
            }
            _ => {}
        }
    }
    // What only this device leaves out stays in the sync folder, and so do the apps' settings which are put back.
    let put_back = look.scan.app_settings
        && look.plan.actions.iter().any(|a| {
            matches!(a, Action::Download { path, expected: None, .. } if app_settings::stays(path))
        });
    let empties = !deleted.is_empty()
        && server.left_out.files == 0
        && match direction {
            Direction::Outgoing => {
                look.scan.file_count() == 0 && look.scan.pending == 0 && !put_back
            }
            _ => look.scan.file_count() + new_files <= deleted.len() as u64,
        };
    let key = |deleted: bool, path: &str, hash: &str, version: Option<&str>| Key {
        direction,
        deleted,
        path: path.to_owned(),
        hash: hash.to_owned(),
        version: version.map(str::to_owned),
    };
    let moves = rules::moves(deleted.iter().map(|d| d.1), added);
    let mut keys = BTreeSet::new();
    let mut all = BTreeSet::new();
    for ((path, hash), moved) in deleted.iter().zip(moves) {
        let gone = key(true, path, hash, None);
        // In a folder which would be left without a file, moves count too.
        if moved.is_none() || empties {
            keys.insert(gone.clone());
        }
        all.insert(gone);
    }
    let removed = keys.len() as u64;
    for (path, hash, version) in &changed {
        let replaced = key(false, path, hash, *version);
        keys.insert(replaced.clone());
        all.insert(replaced);
    }
    let total = look.base.values().filter(|b| !b.dir).count() as u64;
    // A device which joins has few records yet: the share of its files is what counts then.
    let total = if unbased {
        total.max(look.scan.file_count())
    } else {
        total
    };
    let counts = MassCounts {
        deleted: removed,
        changed: changed.len() as u64,
        total,
        added: 0,
    };
    Destructive {
        keys,
        all,
        counts,
        empties,
    }
}

impl Engine {
    /// Stops on a change which waits for a person and is not approved. Returns whether this
    /// device's own change which empties the folder is approved.
    pub(super) fn check_mass(
        &self,
        look: &Look,
        server: &ServerSide,
        joining: bool,
    ) -> Result<bool, Stop> {
        let approved = self.approved()?;
        let rolled_back = self.db.meta("rolled_back")?.is_some();
        let mut allow = false;
        for direction in [Direction::Outgoing, Direction::Incoming] {
            let found = destructive(direction, look, server, joining);
            let approves = |keys: &BTreeSet<Key>| !keys.is_empty() && keys.is_subset(&approved);
            let covered = approves(&found.keys);
            if direction == Direction::Outgoing {
                allow = covered || approves(&found.all);
            }
            // After the server went back, nothing here is replaced unasked, however little.
            let back = rolled_back && direction == Direction::Incoming && found.counts.changed > 0;
            if (back || found.empties) && !covered {
                let change = MassChange {
                    direction,
                    counts: found.counts,
                    token: String::new(),
                    rolled_back: back,
                };
                return Err(self.wait_for_person(change, found.keys)?);
            }
        }
        Ok(allow)
    }

    /// `change`: without its token, which is that of the keys.
    pub(super) fn wait_for_person(
        &self,
        mut change: MassChange,
        keys: BTreeSet<Key>,
    ) -> Result<Stop, DbError> {
        let text = serde_json::to_vec(&keys).map_err(|e| DbError(e.to_string()))?;
        change.token = hash::hash_bytes(&text);
        self.db.set_meta_json(
            "pending",
            &Pending {
                change: change.clone(),
                keys,
            },
        )?;
        Ok(Stop::Status(Status::NeedsConfirm(change)))
    }
}
