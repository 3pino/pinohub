//! The three-way comparison. For every path: what both sides last had in common (`base`), this
//! device (`scan`) and the server (`remote`) give the actions. It reads nothing and changes
//! nothing.
//!
//! The rules which keep content:
//! - Only the server's deletion record removes a local file. A path the server merely does not
//!   list is sent again.
//! - A path without a `base` record is never a deletion: both sides are joined.
//! - A change wins over a deletion.
//!
//! Permissions are compared apart from content ([`crate::permissions`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pinohub_sync_protocol::path as names;
use pinohub_sync_protocol::rules::{with_execute, Permissions};
use pinohub_sync_protocol::{app_settings, hash, Content, Entry, EntryKind};

use crate::db::BaseEntry;
use crate::permissions;
use crate::scan::{Found, Problem, ProblemKind, Scan};

/// The permissions of a file here, and those of its bits which this device changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FilePermissions {
    pub mode: u32,
    pub mine: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// Both sides are the same: record it.
    Adopt {
        path: String,
        base: BaseEntry,
    },
    /// Both sides have nothing: drop the record.
    Forget {
        path: String,
    },
    /// `base`: the server's version it replaces. `permissions`: what is sent with the content.
    Put {
        path: String,
        base: Option<String>,
        permissions: Permissions,
    },
    MakeRemoteDir {
        path: String,
    },
    DeleteRemote {
        path: String,
        base: String,
        dir: bool,
    },
    MakeLocalDir {
        path: String,
        entry: Entry,
    },
    /// `expected`: the content it replaces; `local`: the permissions of that file.
    Download {
        path: String,
        entry: Entry,
        expected: Option<String>,
        local: Option<FilePermissions>,
    },
    /// A file here gets these permissions; no content moves. `record`: the server's entry, where
    /// its content is the file's.
    Chmod {
        path: String,
        mode: u32,
        local: FilePermissions,
        record: Option<Entry>,
    },
    DeleteLocalFile {
        path: String,
        hash: String,
    },
    DeleteLocalDir {
        path: String,
    },
    /// Rename the local file or folder out of the way of the server's one of the same name.
    SetAside {
        path: String,
    },
}

impl Action {
    pub fn path(&self) -> &str {
        match self {
            Action::Adopt { path, .. }
            | Action::Forget { path }
            | Action::Put { path, .. }
            | Action::MakeRemoteDir { path }
            | Action::DeleteRemote { path, .. }
            | Action::MakeLocalDir { path, .. }
            | Action::Download { path, .. }
            | Action::Chmod { path, .. }
            | Action::DeleteLocalFile { path, .. }
            | Action::DeleteLocalDir { path }
            | Action::SetAside { path } => path,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub actions: Vec<Action>,
    pub problems: Vec<Problem>,
}

#[derive(Debug, Clone, Copy)]
enum Here<'a> {
    Absent,
    Dir,
    /// `mode`: None where no permissions are kept. `executable` then is the value it keeps.
    File {
        hash: &'a str,
        executable: bool,
        mode: Option<u32>,
    },
}

struct Sides<'a> {
    base: &'a BTreeMap<String, BaseEntry>,
    scan: &'a Scan,
    remote: &'a BTreeMap<String, Entry>,
    kept: &'a BTreeSet<String>,
    left_out: &'a BTreeSet<String>,
}

/// Of folders and of nothing: a file is the same as an entry when it has its content, and then
/// only the permissions are left to compare.
fn same_as_entry(here: Here<'_>, entry: Option<&Entry>) -> bool {
    match (here, entry) {
        (Here::Absent, None) => true,
        (Here::Dir, Some(e)) => e.kind == EntryKind::Dir,
        _ => false,
    }
}

fn same_as_base(here: Here<'_>, base: Option<&BaseEntry>) -> bool {
    match (here, base) {
        (Here::Absent, None) => true,
        (Here::Dir, Some(b)) => b.dir,
        (
            Here::File {
                hash, executable, ..
            },
            Some(b),
        ) => !b.dir && b.hash == hash && b.executable == executable,
        _ => false,
    }
}

/// The engine sets `synced_ms`.
pub(crate) fn base_of(entry: &Entry) -> BaseEntry {
    let content = entry.content.as_ref();
    BaseEntry {
        dir: entry.kind == EntryKind::Dir,
        hash: content.map(|c| c.hash.clone()).unwrap_or_default(),
        executable: content.is_some_and(|c| c.executable),
        mode: None,
        version: entry.version.clone(),
        synced_ms: 0,
    }
}

fn below<'a, V>(
    map: &'a BTreeMap<String, V>,
    dir: &'a str,
) -> impl Iterator<Item = (&'a String, &'a V)> {
    map.range(format!("{dir}/")..)
        .take_while(move |(path, _)| names::is_under(path, dir))
}

pub(crate) fn changed_at_or_below(
    path: &str,
    base: &BTreeMap<String, BaseEntry>,
    remote: &BTreeMap<String, Entry>,
) -> bool {
    let changed = |(path, entry): (&String, &Entry)| {
        entry.is_live()
            && base.get(path).is_none_or(|b| {
                let now = base_of(entry);
                now.dir != b.dir || now.hash != b.hash || now.executable != b.executable
            })
    };
    remote
        .get_key_value(path)
        .into_iter()
        .chain(below(remote, path))
        .any(changed)
}

impl<'a> Sides<'a> {
    fn here(&self, path: &str) -> Here<'a> {
        match self.scan.files.get(path) {
            None => Here::Absent,
            Some(Found::Dir) => Here::Dir,
            Some(Found::File { hash, mode, .. }) => Here::File {
                hash,
                mode: *mode,
                // Where there is no such permission, the file keeps the value it has.
                executable: mode.map(permissions::executes).unwrap_or_else(|| {
                    match self.base.get(path) {
                        Some(b) if !b.dir => b.executable,
                        _ => self
                            .remote
                            .get(path)
                            .and_then(|e| e.content.as_ref())
                            .is_some_and(|c| c.executable),
                    }
                }),
            },
        }
    }

    /// A file which has the content of the server's.
    fn same_content(
        &self,
        path: &str,
        mode: Option<u32>,
        entry: &Entry,
        content: &Content,
        out: &mut Vec<Action>,
    ) {
        let known = self.base.get(path);
        let base = known.filter(|b| !b.dir);
        let adopt = |mode: Option<u32>, out: &mut Vec<Action>| {
            let mut now = base_of(entry);
            now.mode = mode;
            now.synced_ms = known.map_or(0, |b| b.synced_ms);
            if known != Some(&now) {
                out.push(Action::Adopt {
                    path: path.to_owned(),
                    base: now,
                });
            }
        };
        let Some(shown) = mode else {
            adopt(base.and_then(|b| b.mode), out);
            return;
        };
        let mut mine = permissions::changed_here(shown, base);
        let mut target = permissions::target(shown, mine, content);
        // Joined without a record: the execute permission which either side has is kept.
        if base.is_none() && permissions::executes(shown) && !content.executable {
            mine = permissions::EXECUTE;
            target = content.mode.map_or(shown, |mode| with_execute(mode, true));
        }
        let unsent = permissions::unsent(target, mine, base, content);
        // Only what is new from the server is applied: not again what the storage did not take.
        let apply = target != shown
            && base.is_none_or(|b| b.mode.is_none() || b.version != entry.version);
        if apply {
            out.push(Action::Chmod {
                path: path.to_owned(),
                mode: target,
                local: FilePermissions { mode: shown, mine },
                // Recorded also where the put fails, so that what came from the server is not
                // taken for a change of this device's.
                record: (!unsent || base.is_some()).then(|| entry.clone()),
            });
        }
        if unsent {
            out.push(Action::Put {
                path: path.to_owned(),
                base: Some(entry.version.clone()),
                permissions: permissions::sent(target, mine, base.is_some(), Some(content)),
            });
        } else if !apply {
            adopt(Some(shown), out);
        }
    }

    /// Sends the file here, which replaces the server's `base`. Its permissions first take what
    /// is new of the server's.
    fn send(&self, path: &str, base: Option<String>, out: &mut Vec<Action>) {
        let Here::File {
            executable, mode, ..
        } = self.here(path)
        else {
            return;
        };
        let known = self.base.get(path).filter(|b| !b.dir);
        let there = self
            .remote
            .get(path)
            .filter(|e| e.kind == EntryKind::File)
            .and_then(|e| e.content.as_ref().map(|c| (e, c)));
        let permissions = match (mode, there) {
            (None, _) => Permissions {
                executable,
                mode: None,
            },
            // new to the server
            (Some(shown), None) => permissions::sent(shown, 0, false, None),
            // Both have a file here, and nothing says that they were ever one: this one keeps
            // its own permissions, as it keeps its content.
            (Some(shown), Some((_, content))) if known.is_none() => Permissions {
                executable,
                mode: content.mode.map(|_| shown),
            },
            (Some(shown), Some((entry, content))) => {
                let mine = permissions::changed_here(shown, known);
                let target = permissions::target(shown, mine, content);
                let new = known.is_some_and(|b| b.mode.is_none() || b.version != entry.version);
                if target != shown && new {
                    out.push(Action::Chmod {
                        path: path.to_owned(),
                        mode: target,
                        local: FilePermissions { mode: shown, mine },
                        record: None,
                    });
                }
                permissions::sent(target, mine, true, Some(content))
            }
        };
        out.push(Action::Put {
            path: path.to_owned(),
            base,
            permissions,
        });
    }

    /// The permissions of a file here, and what of them this device changed.
    fn local(&self, path: &str) -> Option<FilePermissions> {
        let Here::File { mode, .. } = self.here(path) else {
            return None;
        };
        let mode = mode?;
        Some(FilePermissions {
            mode,
            mine: permissions::changed_here(mode, self.base.get(path)),
        })
    }

    fn can_give_way(&self, dir: &str) -> bool {
        let unknown = |set: &BTreeSet<String>| set.iter().any(|p| names::is_under(p, dir));
        !unknown(&self.scan.unknown)
            && !unknown(&self.scan.unknown_under)
            && below(&self.scan.files, dir).all(|(path, _)| {
                same_as_base(self.here(path), self.base.get(path))
                    && self.remote.get(path).is_some_and(|e| !e.is_live())
            })
    }

    fn holds_left_out(&self, dir: &str) -> bool {
        self.left_out
            .range(format!("{dir}/")..)
            .next()
            .is_some_and(|path| names::is_under(path, dir))
    }

    fn deleting_all(&self, dir: &str) -> bool {
        !self.holds_left_out(dir)
            && below(self.remote, dir)
                .filter(|(_, e)| e.is_live())
                .all(|(path, e)| {
                    matches!(self.here(path), Here::Absent)
                        && !self.scan.is_unknown(path)
                        && self.base.get(path).is_some_and(|b| b.version == e.version)
                })
    }

    fn decide(&self, path: &str, out: &mut Vec<Action>) {
        let base = self.base.get(path);
        let entry = self.remote.get(path);
        let live = entry.filter(|e| e.is_live());
        let here = self.here(path);
        let path_owned = || path.to_owned();
        let create = |e: &Entry, expected: Option<String>| match e.kind {
            EntryKind::Dir => Action::MakeLocalDir {
                path: path.to_owned(),
                entry: e.clone(),
            },
            _ => Action::Download {
                path: path.to_owned(),
                entry: e.clone(),
                local: expected.as_ref().and_then(|_| self.local(path)),
                expected,
            },
        };

        if let (Here::File { hash, mode, .. }, Some(e)) = (here, live) {
            let file = e.content.as_ref().filter(|_| e.kind == EntryKind::File);
            if let Some(content) = file.filter(|c| c.hash == hash) {
                self.same_content(path, mode, e, content, out);
                return;
            }
        }
        if same_as_entry(here, live) {
            match live {
                None if base.is_some() => out.push(Action::Forget { path: path_owned() }),
                Some(e)
                    if base
                        .is_none_or(|b| b.version != e.version || !same_as_base(here, Some(b))) =>
                {
                    out.push(Action::Adopt {
                        path: path_owned(),
                        base: base_of(e),
                    });
                }
                _ => {}
            }
            return;
        }
        // A settings file without a setting is never sent: the server's takes its place.
        if let (true, Here::File { hash, .. }) = (self.scan.blank.contains(path), &here) {
            if let Some(e) = live.filter(|e| e.kind == EntryKind::File) {
                out.push(create(e, Some((*hash).to_owned())));
            }
            return;
        }
        // What stays of the apps' settings and is gone here is put back.
        if self.scan.app_settings && matches!(here, Here::Absent) && app_settings::stays(path) {
            if let Some(e) = live {
                out.push(create(e, None));
                return;
            }
        }
        // The server lists neither the path nor its deletion: never a reason to delete.
        if base.is_some() && entry.is_none() {
            match here {
                Here::Absent => out.push(Action::Forget { path: path_owned() }),
                Here::File { .. } => self.send(path, None, out),
                Here::Dir => out.push(Action::MakeRemoteDir { path: path_owned() }),
            }
            return;
        }

        // Of a file on both sides only the content counts here.
        let files = matches!(here, Here::File { .. })
            && live.is_some_and(|e| e.kind == EntryKind::File);
        let here_changed = match (here, base) {
            (Here::File { hash, .. }, Some(b)) if files && !b.dir => b.hash != hash,
            _ => !same_as_base(here, base),
        };
        let server_changed = match base {
            None => live.is_some(),
            Some(b) => !live.is_some_and(|e| {
                e.version == b.version || {
                    let now = base_of(e);
                    now.dir == b.dir
                        && now.hash == b.hash
                        && (files || now.executable == b.executable)
                }
            }),
        };

        match (here_changed, server_changed) {
            (false, false) => {}
            // Only the server changed: follow it.
            (false, true) => match (here, live) {
                (Here::Absent, Some(e)) => out.push(create(e, None)),
                (Here::File { hash, .. }, Some(e)) if e.kind == EntryKind::File => {
                    out.push(create(e, Some(hash.to_owned())));
                }
                (Here::File { hash, .. }, live) => {
                    out.push(Action::DeleteLocalFile {
                        path: path_owned(),
                        hash: hash.to_owned(),
                    });
                    if let Some(e) = live {
                        out.push(create(e, None));
                    }
                }
                (Here::Dir, Some(e)) => self.folder_to_file(path, e, base, out),
                (Here::Dir, None) => out.push(Action::DeleteLocalDir { path: path_owned() }),
                (Here::Absent, None) => {}
            },
            // Only this device changed: send it.
            (true, false) => match (here, live) {
                // A folder which holds what this device leaves out stays on the server, and is
                // not made here again: its record says that it was had. One which holds what is
                // new here (also what was left out until now) is made again with it.
                (Here::Absent, Some(e))
                    if e.kind == EntryKind::Dir
                        && (self.holds_left_out(path)
                            || changed_at_or_below(path, self.base, self.remote)) => {}
                (Here::Absent, Some(e)) => out.push(Action::DeleteRemote {
                    path: path_owned(),
                    base: e.version.clone(),
                    dir: e.kind == EntryKind::Dir,
                }),
                (Here::Absent, None) => {}
                (Here::Dir, Some(e)) => {
                    out.push(Action::DeleteRemote {
                        path: path_owned(),
                        base: e.version.clone(),
                        dir: false,
                    });
                    out.push(Action::MakeRemoteDir { path: path_owned() });
                }
                (Here::Dir, None) => {
                    // A kept folder holds excluded files only, unless something new is in it.
                    if self.kept.contains(path) && below(&self.scan.files, path).next().is_none() {
                        out.push(Action::DeleteLocalDir { path: path_owned() });
                    } else {
                        out.push(Action::MakeRemoteDir { path: path_owned() });
                    }
                }
                (Here::File { .. }, Some(e)) if e.kind == EntryKind::Dir => {
                    if self.deleting_all(path) {
                        out.push(Action::DeleteRemote {
                            path: path_owned(),
                            base: e.version.clone(),
                            dir: true,
                        });
                        self.send(path, None, out);
                    } else {
                        out.push(Action::SetAside { path: path_owned() });
                    }
                }
                (Here::File { .. }, live) => {
                    self.send(path, live.map(|e| e.version.clone()), out);
                }
            },
            // Both changed, differently.
            (true, true) => match (here, live) {
                // a change wins over a deletion
                (Here::Absent, Some(e)) => out.push(create(e, None)),
                (Here::File { .. }, None) => self.send(path, None, out),
                (Here::Dir, None) => out.push(Action::MakeRemoteDir { path: path_owned() }),
                // the server decides by the folder's setting
                (Here::File { .. }, Some(e)) if e.kind == EntryKind::File => {
                    let base = base.filter(|b| !b.dir).map(|b| b.version.clone());
                    self.send(path, base, out);
                }
                (Here::File { .. }, Some(_)) => {
                    out.push(Action::SetAside { path: path_owned() });
                }
                (Here::Dir, Some(e)) => self.folder_to_file(path, e, base, out),
                (Here::Absent, None) => {}
            },
        }
    }

    fn folder_to_file(
        &self,
        path: &str,
        entry: &Entry,
        base: Option<&BaseEntry>,
        out: &mut Vec<Action>,
    ) {
        if base.is_some_and(|b| b.dir) && self.can_give_way(path) {
            out.push(Action::DeleteLocalDir {
                path: path.to_owned(),
            });
            out.push(Action::Download {
                path: path.to_owned(),
                entry: entry.clone(),
                expected: None,
                local: None,
            });
        } else {
            out.push(Action::SetAside {
                path: path.to_owned(),
            });
        }
    }
}

pub(crate) fn plan(
    base: &BTreeMap<String, BaseEntry>,
    scan: &Scan,
    remote: &BTreeMap<String, Entry>,
    kept: &BTreeSet<String>,
    left_out: &BTreeSet<String>,
) -> Plan {
    let sides = Sides {
        base,
        scan,
        remote,
        kept,
        left_out,
    };
    let paths: BTreeSet<&str> = base
        .keys()
        .chain(scan.files.keys())
        .chain(remote.keys())
        .map(String::as_str)
        .collect();
    let mut actions = Vec::new();
    for path in paths.into_iter().filter(|p| !scan.is_unknown(p)) {
        sides.decide(path, &mut actions);
    }
    // What is below a renamed folder is compared again in the next cycle.
    let aside: Vec<String> = actions
        .iter()
        .filter(|a| matches!(a, Action::SetAside { .. }))
        .map(|a| a.path().to_owned())
        .collect();
    actions.retain(|a| !aside.iter().any(|dir| names::is_under(a.path(), dir)));
    keep_through_moves(&mut actions, base, scan, remote);
    let mut plan = Plan {
        actions,
        problems: Vec::new(),
    };
    drop_clashes(&mut plan, scan, remote);
    plan
}

/// Where no permissions are kept, a file which was moved or renamed would be sent as a new one
/// without them: it takes those of the file of the same content which is gone.
fn keep_through_moves(
    actions: &mut [Action],
    base: &BTreeMap<String, BaseEntry>,
    scan: &Scan,
    remote: &BTreeMap<String, Entry>,
) {
    let mut gone: HashMap<&str, Vec<&str>> = HashMap::new();
    for action in actions.iter() {
        let Action::DeleteRemote {
            path, dir: false, ..
        } = action
        else {
            continue;
        };
        if let Some((path, known)) = base.get_key_value(path) {
            gone.entry(&known.hash).or_default().push(path);
        }
    }
    for action in actions.iter_mut() {
        let Action::Put {
            path, permissions, ..
        } = action
        else {
            continue;
        };
        let Some(Found::File {
            hash: content,
            mode: None,
            ..
        }) = scan.files.get(path)
        else {
            continue;
        };
        if base.contains_key(path) || remote.get(path).is_some_and(Entry::is_live) {
            continue;
        }
        // empty files are not taken for one another
        let from = gone.get(content.as_str()).filter(|_| content != hash::EMPTY_HASH);
        let named = |old: &&&str| names::file_name(old) == names::file_name(path);
        let was = from
            .and_then(|from| from.iter().find(named).or(from.first()))
            .and_then(|old| remote.get(*old))
            .and_then(|entry| entry.content.as_ref());
        if let Some(was) = was {
            *permissions = Permissions {
                executable: was.executable,
                mode: was.mode,
            };
        }
    }
}

/// Drops the creations which would give one side two names differing only by case.
fn drop_clashes(plan: &mut Plan, scan: &Scan, remote: &BTreeMap<String, Entry>) {
    let mut gone_there = BTreeSet::new();
    let mut gone_here = BTreeSet::new();
    for action in &plan.actions {
        match action {
            Action::DeleteRemote { path, .. } => {
                gone_there.insert(path.clone());
            }
            Action::DeleteLocalFile { path, .. }
            | Action::DeleteLocalDir { path }
            | Action::SetAside { path } => {
                gone_here.insert(path.clone());
            }
            _ => {}
        }
    }
    let mut there: HashMap<String, String> = remote
        .iter()
        .filter(|(path, e)| e.is_live() && !gone_there.contains(*path))
        .map(|(path, _)| (names::path_key(path), path.clone()))
        .collect();
    let mut here: HashMap<String, String> = scan
        .files
        .keys()
        .filter(|path| !gone_here.contains(*path))
        .map(|path| (names::path_key(path), path.clone()))
        .collect();
    let problems = &mut plan.problems;
    plan.actions.retain(|action| {
        let taken = match action {
            Action::Put {
                path, base: None, ..
            }
            | Action::MakeRemoteDir { path } => {
                there
                    .entry(names::path_key(path))
                    .or_insert_with(|| path.clone())
                    != path
            }
            Action::Download {
                path,
                expected: None,
                ..
            }
            | Action::MakeLocalDir { path, .. } => {
                here.entry(names::path_key(path))
                    .or_insert_with(|| path.clone())
                    != path
            }
            _ => false,
        };
        if taken {
            problems.push(Problem {
                path: action.path().to_owned(),
                kind: ProblemKind::NameClash,
            });
        }
        !taken
    });
}

#[cfg(test)]
mod tests {
    use pinohub_sync_protocol::{Author, Via};

    use super::*;

    #[derive(Debug, Clone, Copy)]
    enum Side {
        None,
        File(&'static str),
        Dir,
        /// The server's deletion record.
        Deleted,
    }

    fn base(side: Side) -> BTreeMap<String, BaseEntry> {
        let (dir, hash) = match side {
            Side::File(h) => (false, h),
            Side::Dir => (true, ""),
            _ => return BTreeMap::new(),
        };
        let entry = BaseEntry {
            dir,
            hash: hash.into(),
            executable: false,
            mode: None,
            version: "v1".into(),
            synced_ms: 0,
        };
        BTreeMap::from([("p".to_owned(), entry)])
    }

    fn here(side: Side) -> Scan {
        let mut scan = Scan::default();
        match side {
            Side::File(h) => {
                scan.files.insert(
                    "p".into(),
                    Found::File {
                        hash: h.into(),
                        size: 1,
                        mode: None,
                        modified_ms: 0,
                    },
                );
            }
            Side::Dir => {
                scan.files.insert("p".into(), Found::Dir);
            }
            _ => {}
        }
        scan
    }

    /// `version`: "v1" is the one of `base`.
    fn entry(side: Side, version: &str) -> BTreeMap<String, Entry> {
        let kind = match side {
            Side::None => return BTreeMap::new(),
            Side::File(_) => EntryKind::File,
            Side::Dir => EntryKind::Dir,
            Side::Deleted => EntryKind::Deleted,
        };
        let content = match side {
            Side::File(h) => Some(Content {
                hash: h.into(),
                size: 1,
                executable: false,
                mode: None,
                modified_ms: 0,
                edited_ms: None,
            }),
            _ => None,
        };
        let entry = Entry {
            path: "p".into(),
            kind,
            content,
            version: version.into(),
            seq: 1,
            at_ms: 0,
            author: Author {
                device: String::new(),
                device_id: String::new(),
                user: String::new(),
                via: Via::Device,
            },
        };
        BTreeMap::from([("p".to_owned(), entry)])
    }

    fn actions(was: Side, local: Side, server: Side, version: &str) -> Vec<String> {
        plan(
            &base(was),
            &here(local),
            &entry(server, version),
            &BTreeSet::new(),
            &BTreeSet::new(),
        )
        .actions
        .iter()
        .map(|a| match a {
            Action::Adopt { .. } => "adopt".into(),
            Action::Forget { .. } => "forget".into(),
            Action::Put { base, .. } => format!("put({})", base.as_deref().unwrap_or("new")),
            Action::MakeRemoteDir { .. } => "remote mkdir".into(),
            Action::DeleteRemote { .. } => "remote delete".into(),
            Action::MakeLocalDir { .. } => "mkdir".into(),
            Action::Download { expected, .. } => {
                format!("get({})", expected.as_deref().unwrap_or("new"))
            }
            Action::DeleteLocalFile { .. } => "delete".into(),
            Action::DeleteLocalDir { .. } => "rmdir".into(),
            Action::SetAside { .. } => "set aside".into(),
            Action::Chmod { mode, .. } => format!("chmod({mode:o})"),
        })
        .collect()
    }

    #[test]
    fn the_table_of_three_states() {
        use Side::{Deleted, Dir, File, None};
        #[rustfmt::skip]
        let table: &[(Side, Side, Side, &str, &[&str])] = &[
            // base     here       server     version  actions
            (File("a"), File("a"), File("a"), "v1", &[]),
            (File("a"), File("a"), File("b"), "v2", &["get(a)"]),
            (File("a"), File("a"), Deleted,   "v2", &["delete"]),
            (File("a"), File("b"), File("a"), "v1", &["put(v1)"]),
            (File("a"), None,      File("a"), "v1", &["remote delete"]),
            (File("a"), File("b"), File("b"), "v2", &["adopt"]),
            (File("a"), File("b"), File("c"), "v2", &["put(v1)"]),
            (File("a"), File("b"), Deleted,   "v2", &["put(new)"]),
            (File("a"), None,      File("b"), "v2", &["get(new)"]),
            (File("a"), None,      Deleted,   "v2", &["forget"]),
            // without a base record nothing is a deletion
            (None,      File("a"), None,      "",   &["put(new)"]),
            (None,      File("a"), Deleted,   "v2", &["put(new)"]),
            (None,      None,      File("a"), "v2", &["get(new)"]),
            (None,      None,      Deleted,   "v2", &[]),
            (None,      File("a"), File("a"), "v2", &["adopt"]),
            (None,      File("a"), File("b"), "v2", &["put(new)"]),
            // the server does not list it, but has no deletion record either
            (File("a"), File("a"), None,      "",   &["put(new)"]),
            (File("a"), None,      None,      "",   &["forget"]),
            (Dir,       Dir,       Deleted,   "v2", &["rmdir"]),
            (Dir,       None,      Dir,       "v1", &["remote delete"]),
            (None,      Dir,       None,      "",   &["remote mkdir"]),
            (None,      None,      Dir,       "v2", &["mkdir"]),
            (File("a"), File("a"), Dir,       "v2", &["delete", "mkdir"]),
            (File("a"), Dir,       File("a"), "v1", &["remote delete", "remote mkdir"]),
            (Dir,       Dir,       File("a"), "v2", &["rmdir", "get(new)"]),
            (Dir,       File("a"), Dir,       "v1", &["remote delete", "put(new)"]),
            (None,      File("a"), Dir,       "v2", &["set aside"]),
            (None,      Dir,       File("a"), "v2", &["set aside"]),
            (File("a"), File("b"), Dir,       "v2", &["set aside"]),
        ];
        for (was, local, server, version, expected) in table {
            assert_eq!(
                actions(*was, *local, *server, version),
                *expected,
                "base {was:?}, here {local:?}, server {server:?} {version}"
            );
        }
    }

    /// A file of one content on all sides which have it. `was`: the mode in the record, None: a
    /// record without one.
    fn modes(
        was: Option<Option<u32>>,
        shown: u32,
        server: Option<u32>,
        version: &str,
    ) -> Vec<String> {
        let mut record = base(Side::File("a"));
        match was {
            Some(mode) => record.get_mut("p").expect("record").mode = mode,
            None => record.clear(),
        }
        let mut scan = here(Side::File("a"));
        let Some(Found::File { mode, .. }) = scan.files.get_mut("p") else {
            unreachable!("a file")
        };
        *mode = Some(shown);
        let mut remote = entry(Side::File("a"), version);
        let content = remote.get_mut("p").and_then(|e| e.content.as_mut());
        content.expect("content").mode = server;
        let none = BTreeSet::new();
        plan(&record, &scan, &remote, &none, &none)
            .actions
            .iter()
            .map(|a| match a {
                Action::Adopt { base, .. } => format!("adopt({:o})", base.mode.unwrap_or(0)),
                Action::Put {
                    base, permissions, ..
                } => format!(
                    "put({}, {:?})",
                    base.as_deref().unwrap_or("new"),
                    permissions.mode.map(|m| format!("{m:o}"))
                ),
                Action::Chmod { mode, .. } => format!("chmod({mode:o})"),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn permissions_of_the_same_content() {
        // a record of before permissions were recorded: nothing is sent or changed
        assert_eq!(modes(Some(None), 0o666, None, "v1"), ["adopt(666)"]);
        assert_eq!(modes(Some(Some(0o666)), 0o666, None, "v1"), [""; 0]);
        // changed here, changed there
        assert_eq!(
            modes(Some(Some(0o644)), 0o600, None, "v1"),
            ["put(v1, Some(\"600\"))"]
        );
        assert_eq!(
            modes(Some(Some(0o644)), 0o644, Some(0o600), "v2"),
            ["chmod(600)"]
        );
        // other bits on each side: both
        assert_eq!(
            modes(Some(Some(0o644)), 0o664, Some(0o600), "v2"),
            ["chmod(620)", "put(v2, Some(\"620\"))"]
        );
        // what the server has is not set again where it did not stay
        assert_eq!(modes(Some(Some(0o644)), 0o644, Some(0o666), "v1"), [""; 0]);
        // the server has a mode, of which the record knows nothing
        assert_eq!(modes(Some(None), 0o664, Some(0o600), "v1"), ["chmod(600)"]);
        // joining: the server's, or the execute permission of either side
        assert_eq!(modes(None, 0o664, None, "v1"), ["adopt(664)"]);
        assert_eq!(modes(None, 0o755, None, "v1"), ["put(v1, None)"]);
        assert_eq!(modes(None, 0o664, Some(0o600), "v1"), ["chmod(600)"]);
    }

    #[test]
    fn an_unknown_path_is_left_alone() {
        let mut scan = Scan::default();
        scan.unknown_under.insert("p".into());
        let remote = entry(Side::File("a"), "v1");
        let none = BTreeSet::new();
        let p = plan(&base(Side::File("a")), &scan, &remote, &none, &none);
        assert!(p.actions.is_empty());
    }

    #[test]
    fn a_folder_which_holds_what_is_left_out_is_not_deleted() {
        let none = BTreeSet::new();
        let left = BTreeSet::from(["p/video.mp4".to_owned()]);
        let server = entry(Side::Dir, "v1");
        let p = plan(&base(Side::Dir), &Scan::default(), &server, &none, &left);
        assert!(p.actions.is_empty());
        // nor one which holds what this device never had: the file is received, with its folder
        let mut news = server.clone();
        let file = entry(Side::File("b"), "v1").remove("p").expect("entry");
        news.insert("p/new.md".into(), file);
        let p = plan(&base(Side::Dir), &Scan::default(), &news, &none, &none);
        assert!(matches!(p.actions.as_slice(), [Action::Download { .. }]));
        // a file which took the folder's place here does not take the server's folder with it
        let p = plan(
            &base(Side::Dir),
            &here(Side::File("a")),
            &server,
            &none,
            &left,
        );
        assert!(matches!(p.actions.as_slice(), [Action::SetAside { .. }]));
    }
}
