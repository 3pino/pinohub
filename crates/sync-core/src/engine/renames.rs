//! Names which differ only by case (or Unicode normalisation).
//!
//! A rename of that kind on the server cannot be compared as a deletion and a new file: the new
//! name cannot be made beside the old one, so the old one would go and nothing come. Before the
//! sides are compared, the local name follows the server's.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pinohub_sync_protocol::path as names;
use pinohub_sync_protocol::{Entry, EntryKind};

use super::{Engine, Stop};
use crate::db::{BaseEntry, DbError};
use crate::plan;
use crate::scan::{Problem, ProblemKind};

impl Engine {
    /// Renames local files and folders, with their records, to the server's spelling. A rename
    /// made here is taken back, and listed, while the server has changes under the old name.
    /// Returns the paths which cannot be compared in this cycle.
    pub(super) fn follow_renames(
        &self,
        server: &BTreeMap<String, Entry>,
        problems: &mut Vec<Problem>,
    ) -> Result<BTreeSet<String>, Stop> {
        let mut held = BTreeSet::new();
        let mut base = self.db.base_all()?;
        let live: HashMap<String, &String> = server
            .iter()
            .filter(|(_, e)| e.is_live())
            .map(|(path, _)| (names::path_key(path), path))
            .collect();
        let mut records: Vec<String> = base.keys().cloned().collect();
        // a folder before what is in it
        records.sort_by_key(|path| names::depth(path));
        let mut next = 0;
        while next < records.len() {
            let path = records[next].clone();
            next += 1;
            let Some(is_dir) = base.get(&path).map(|b| b.dir) else {
                continue;
            };
            // the server's new name for it, or None when this device may have renamed it
            let renamed = if server.get(&path).is_some_and(Entry::is_live) {
                if !plan::changed_at_or_below(&path, &base, server) {
                    continue;
                }
                None
            } else {
                let Some(&new) = live.get(&names::path_key(&path)) else {
                    continue;
                };
                let same_kind = server
                    .get(new)
                    .is_some_and(|e| (e.kind == EntryKind::Dir) == is_dir);
                if base.contains_key(new)
                    || names::parent(new) != names::parent(&path)
                    || !same_kind
                {
                    continue;
                }
                Some(new)
            };
            let Ok(found) = self.local().spellings(&path) else {
                continue;
            };
            // Only where the folder holds one name of this kind: of two, each is its own.
            let [(name, dir)] = found.as_slice() else {
                continue;
            };
            if *dir != is_dir {
                continue;
            }
            let from = names::join(names::parent(&path), name);
            match renamed {
                Some(new) => {
                    if from != *new && self.local().respell(&from, new).is_err() {
                        problems.push(Problem {
                            path: from,
                            kind: ProblemKind::Blocked,
                        });
                        held.insert(path);
                        held.insert(new.clone());
                        continue;
                    }
                    self.move_records(&mut base, &path, new)?;
                    for other in &mut records[next..] {
                        if names::is_under(other, &path) {
                            *other = format!("{new}{}", &other[path.len()..]);
                        }
                    }
                }
                None if from != path => {
                    if self.local().respell(&from, &path).is_ok() {
                        problems.push(Problem {
                            path: from,
                            kind: ProblemKind::NameClash,
                        });
                    } else {
                        problems.push(Problem {
                            path: from,
                            kind: ProblemKind::Blocked,
                        });
                        held.insert(path);
                    }
                }
                None => {}
            }
        }
        Ok(held)
    }

    /// Moves the records of a path, and of what is below it, to another name.
    fn move_records(
        &self,
        base: &mut BTreeMap<String, BaseEntry>,
        from: &str,
        to: &str,
    ) -> Result<(), DbError> {
        let moves = |path: &str| path == from || names::is_under(path, from);
        let renamed = |path: &str| format!("{to}{}", &path[from.len()..]);
        let records: Vec<String> = base.keys().filter(|p| moves(p)).cloned().collect();
        self.db.batch(|db| {
            for path in &records {
                if let Some(entry) = base.remove(path) {
                    db.remove_base(path)?;
                    db.set_base(&renamed(path), &entry)?;
                    base.insert(renamed(path), entry);
                }
            }
            for path in db.kept()?.iter().filter(|p| moves(p)) {
                db.remove_kept(path)?;
                db.add_kept(&renamed(path))?;
            }
            Ok(())
        })
    }
}
