//! The three-way comparison. For every path: what both sides last had in common (`base`), this
//! device (`scan`) and the server (`remote`) give the actions. It reads nothing and changes
//! nothing.
//!
//! The rules which keep content:
//! - Only the server's deletion record removes a local file. A path the server merely does not
//!   list is sent again.
//! - A path without a `base` record is never a deletion: both sides are joined.
//! - A change wins over a deletion.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pinohub_sync_protocol::path as names;
use pinohub_sync_protocol::{app_settings, Entry, EntryKind};

use crate::db::BaseEntry;
use crate::scan::{Found, Problem, ProblemKind, Scan};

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
    /// Send a file. `base`: the server's version it replaces.
    Put {
        path: String,
        base: Option<String>,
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
    /// Receive a file. `expected`: the content it replaces.
    Download {
        path: String,
        entry: Entry,
        expected: Option<String>,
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
    File { hash: &'a str, executable: bool },
}

struct Sides<'a> {
    base: &'a BTreeMap<String, BaseEntry>,
    scan: &'a Scan,
    remote: &'a BTreeMap<String, Entry>,
    kept: &'a BTreeSet<String>,
    left_out: &'a BTreeSet<String>,
}

fn same_as_entry(here: Here<'_>, entry: Option<&Entry>) -> bool {
    match (here, entry) {
        (Here::Absent, None) => true,
        (Here::Dir, Some(e)) => e.kind == EntryKind::Dir,
        (Here::File { hash, executable }, Some(e)) => e
            .content
            .as_ref()
            .is_some_and(|c| c.hash == hash && c.executable == executable),
        _ => false,
    }
}

fn same_as_base(here: Here<'_>, base: Option<&BaseEntry>) -> bool {
    match (here, base) {
        (Here::Absent, None) => true,
        (Here::Dir, Some(b)) => b.dir,
        (Here::File { hash, executable }, Some(b)) => {
            !b.dir && b.hash == hash && b.executable == executable
        }
        _ => false,
    }
}

/// The record for a path on which both sides agree. The engine sets `synced_ms`.
pub(crate) fn base_of(entry: &Entry) -> BaseEntry {
    let content = entry.content.as_ref();
    BaseEntry {
        dir: entry.kind == EntryKind::Dir,
        hash: content.map(|c| c.hash.clone()).unwrap_or_default(),
        executable: content.is_some_and(|c| c.executable),
        version: entry.version.clone(),
        synced_ms: 0,
    }
}

/// The paths below a folder, of a map sorted by path.
fn below<'a, V>(
    map: &'a BTreeMap<String, V>,
    dir: &'a str,
) -> impl Iterator<Item = (&'a String, &'a V)> {
    map.range(format!("{dir}/")..)
        .take_while(move |(path, _)| names::is_under(path, dir))
}

/// Whether the server has, at a path or below it, a file or folder which is not the one both sides
/// had.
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
            Some(Found::File {
                hash, executable, ..
            }) => Here::File {
                hash,
                // Where there is no such permission, the file keeps the value it has.
                executable: executable.unwrap_or_else(|| match self.base.get(path) {
                    Some(b) if !b.dir => b.executable,
                    _ => self
                        .remote
                        .get(path)
                        .and_then(|e| e.content.as_ref())
                        .is_some_and(|c| c.executable),
                }),
            },
        }
    }

    /// Whether everything in a local folder is unchanged and deleted on the server, so that the
    /// folder can give way to a file.
    fn can_give_way(&self, dir: &str) -> bool {
        let unknown = |set: &BTreeSet<String>| set.iter().any(|p| names::is_under(p, dir));
        !unknown(&self.scan.unknown)
            && !unknown(&self.scan.unknown_under)
            && below(&self.scan.files, dir).all(|(path, _)| {
                same_as_base(self.here(path), self.base.get(path))
                    && self.remote.get(path).is_some_and(|e| !e.is_live())
            })
    }

    /// Whether the server has something in a folder which this device leaves out.
    fn holds_left_out(&self, dir: &str) -> bool {
        self.left_out
            .range(format!("{dir}/")..)
            .next()
            .is_some_and(|path| names::is_under(path, dir))
    }

    /// Whether this device is deleting everything the server has in a folder.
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
        let put = |base: Option<String>| Action::Put {
            path: path.to_owned(),
            base,
        };
        let create = |e: &Entry, expected: Option<String>| match e.kind {
            EntryKind::Dir => Action::MakeLocalDir {
                path: path.to_owned(),
                entry: e.clone(),
            },
            _ => Action::Download {
                path: path.to_owned(),
                entry: e.clone(),
                expected,
            },
        };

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
            out.push(match here {
                Here::Absent => Action::Forget { path: path_owned() },
                Here::File { .. } => put(None),
                Here::Dir => Action::MakeRemoteDir { path: path_owned() },
            });
            return;
        }

        let here_changed = !same_as_base(here, base);
        let server_changed = match base {
            None => live.is_some(),
            Some(b) => !live.is_some_and(|e| {
                e.version == b.version || {
                    let now = base_of(e);
                    now.dir == b.dir && now.hash == b.hash && now.executable == b.executable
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
                    // a file became a folder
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
                        out.push(put(None));
                    } else {
                        out.push(Action::SetAside { path: path_owned() });
                    }
                }
                (Here::File { .. }, live) => out.push(put(live.map(|e| e.version.clone()))),
            },
            // Both changed, differently.
            (true, true) => match (here, live) {
                // a change wins over a deletion
                (Here::Absent, Some(e)) => out.push(create(e, None)),
                (Here::File { .. }, None) => out.push(put(None)),
                (Here::Dir, None) => out.push(Action::MakeRemoteDir { path: path_owned() }),
                // the server decides by the folder's setting
                (Here::File { .. }, Some(e)) if e.kind == EntryKind::File => {
                    out.push(put(base.filter(|b| !b.dir).map(|b| b.version.clone())));
                }
                (Here::File { .. }, Some(_)) => {
                    out.push(Action::SetAside { path: path_owned() });
                }
                (Here::Dir, Some(e)) => self.folder_to_file(path, e, base, out),
                (Here::Absent, None) => {}
            },
        }
    }

    /// The server has a file where this device has a folder.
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
    let mut plan = Plan {
        actions,
        problems: Vec::new(),
    };
    drop_clashes(&mut plan, scan, remote);
    plan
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
            Action::Put { path, base: None } | Action::MakeRemoteDir { path } => {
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
    use pinohub_sync_protocol::{Author, Content, Via};

    use super::*;

    /// One side of one path in the table below.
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
                        executable: Some(false),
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
            // folders
            (Dir,       Dir,       Deleted,   "v2", &["rmdir"]),
            (Dir,       None,      Dir,       "v1", &["remote delete"]),
            (None,      Dir,       None,      "",   &["remote mkdir"]),
            (None,      None,      Dir,       "v2", &["mkdir"]),
            // a file and a folder of one name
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
