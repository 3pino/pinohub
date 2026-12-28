//! Reads the local folder. What cannot be read is marked unknown, so that it is never taken as a
//! deletion; links are not followed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use pinohub_sync_protocol::exclude::Excludes;
use pinohub_sync_protocol::path as names;
use pinohub_sync_protocol::Failure;

use crate::db::Cached;
use crate::fsutil;
use crate::Interrupt;

/// How close to its reading a change may be for the next scan to read the file again.
const RACY_NS: i64 = 2_000_000_000;

/// A file or a folder which is not synchronised, for the list the person sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub kind: ProblemKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    /// A name which cannot be used on every device.
    InvalidName,
    /// Differs from another name only by case.
    NameClash,
    /// A symbolic link or a junction.
    Link,
    /// Neither a file nor a folder.
    Special,
    /// Another file system is mounted here. While it is away the folder is empty, which must not
    /// be taken as deletions: so nothing in it is synchronised.
    OtherFileSystem,
    Unreadable,
    /// Something at or above the path keeps it from being written.
    Blocked,
    /// The server sent a path or a content which cannot be used.
    BadServerEntry,
    /// The server refused it.
    Rejected(String),
    /// The server could not apply it; it is tried again.
    Server(Failure),
    /// Writing or removing it failed.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Dir,
    File {
        hash: String,
        size: u64,
        /// None where the system has no such permission.
        executable: Option<bool>,
        modified_ms: i64,
    },
}

#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub files: BTreeMap<String, Found>,
    /// Paths whose state is not known.
    pub unknown: BTreeSet<String>,
    /// Paths of which nothing at or below them is known.
    pub unknown_under: BTreeSet<String>,
    /// Settings files without a setting (「アプリの設定」): never sent.
    pub blank: BTreeSet<String>,
    /// The folder is 「アプリの設定」: what [`app_settings::stays`] names is put back once it is gone.
    pub app_settings: bool,
    pub problems: Vec<Problem>,
    /// Files being written: left for a later cycle.
    pub pending: u32,
    pub cache: HashMap<String, Cached>,
    /// When the scan began (this device's clock).
    pub started_ms: i64,
}

impl Scan {
    pub fn is_unknown(&self, path: &str) -> bool {
        self.unknown.contains(path)
            || self.unknown_under.contains(path)
            || names::ancestors(path).any(|a| self.unknown_under.contains(a))
    }

    pub fn file_count(&self) -> u64 {
        self.files
            .values()
            .filter(|f| matches!(f, Found::File { .. }))
            .count() as u64
    }

    pub(crate) fn problem(&mut self, path: &str, kind: ProblemKind) {
        self.problems.push(Problem {
            path: path.to_owned(),
            kind,
        });
        self.unknown_under.insert(path.to_owned());
    }

    pub(crate) fn wait(&mut self, path: &str) {
        self.pending += 1;
        self.unknown.insert(path.to_owned());
    }
}

pub(crate) struct Options<'a> {
    pub root: &'a Path,
    pub excludes: &'a Excludes,
    /// Files modified more recently than this are left for later.
    pub quiet: Duration,
    /// The storage keeps the execute permission.
    pub permissions: bool,
    /// The paths which win when two differ only by case: those synchronised or on the server.
    pub preferred: &'a BTreeSet<String>,
    pub cache: &'a HashMap<String, Cached>,
    /// The reading fails when it is asked to end.
    pub interrupt: &'a Interrupt,
    /// Asked while a file is read: whether the storage of the folder is still there.
    pub present: &'a dyn Fn() -> bool,
    /// Android's media store names the files here: see [`pending_of`].
    pub media_store: bool,
}

/// NAME of `.pending-<digits>-NAME`: Android's media store renames a file so while another app writes it, and back
/// when it is done.
fn pending_of(name: &str) -> Option<&str> {
    let (expires, of) = name.strip_prefix(".pending-")?.split_once('-')?;
    let pending = !expires.is_empty() && expires.bytes().all(|b| b.is_ascii_digit());
    (pending && !of.is_empty()).then_some(of)
}

/// Fails only when the folder itself cannot be read.
pub(crate) fn scan(options: &Options<'_>) -> io::Result<Scan> {
    let mut scan = Scan {
        started_ms: fsutil::now_ms(),
        ..Scan::default()
    };
    let file_system = fsutil::file_system(&fs::metadata(options.root)?);
    walk(options, file_system, options.root, None, &mut scan)?;
    drop_clashes(options.preferred, &mut scan);
    Ok(scan)
}

fn walk(
    options: &Options<'_>,
    file_system: Option<u64>,
    dir: &Path,
    rel: Option<&str>,
    scan: &mut Scan,
) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    // the files of this folder which are being written now, by the name they have otherwise
    let mut written = Vec::new();
    for entry in entries {
        if options.interrupt.is_requested() {
            return Err(io::Error::other("asked to end"));
        }
        let name = match entry.file_name().into_string() {
            Ok(name) => name,
            Err(name) => {
                // No synchronised path has such a name, so nothing else needs to be unknown.
                scan.problems.push(Problem {
                    path: names::join(rel, &name.to_string_lossy()),
                    kind: ProblemKind::InvalidName,
                });
                continue;
            }
        };
        let path = names::join(rel, &name);
        if options.media_store {
            if let Some(of) = pending_of(&name) {
                written.push(names::join(rel, of));
            }
        }
        let full = entry.path();
        let meta = match fs::symlink_metadata(&full) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                scan.wait(&path);
                scan.unknown_under.insert(path);
                continue;
            }
            Err(_) => {
                scan.problem(&path, ProblemKind::Unreadable);
                continue;
            }
        };
        if options.excludes.is_excluded(&path, meta.is_dir()) {
            continue;
        }
        if meta.file_type().is_symlink() {
            scan.problem(&path, ProblemKind::Link);
        } else if names::check_name(&name).is_err() {
            scan.problem(&path, ProblemKind::InvalidName);
        } else if meta.is_dir() && fsutil::file_system(&meta) != file_system {
            scan.problem(&path, ProblemKind::OtherFileSystem);
        } else if meta.is_dir() {
            scan.files.insert(path.clone(), Found::Dir);
            if walk(options, file_system, &full, Some(&path), scan).is_err() {
                scan.problem(&path, ProblemKind::Unreadable);
            }
        } else if meta.is_file() {
            read_file(options, &full, path, &meta, scan);
        } else {
            scan.problem(&path, ProblemKind::Special);
        }
    }
    // not there, but not deleted either
    for path in written {
        if !scan.files.contains_key(&path) {
            scan.unknown.insert(path);
        }
    }
    Ok(())
}

fn read_file(
    options: &Options<'_>,
    full: &Path,
    path: String,
    meta: &fs::Metadata,
    scan: &mut Scan,
) {
    let stat = fsutil::stat_of(full, meta);
    let modified_ms = stat.modified_ms();
    // A time far in the future is a wrong clock, not a file being written.
    let quiet_ms = options.quiet.as_millis() as u64;
    if scan.started_ms.abs_diff(modified_ms) < quiet_ms {
        scan.wait(&path);
        return;
    }
    let cached = options.cache.get(&path);
    let (hash, racy) = match cached {
        Some(c) if c.stat == stat && !c.racy => (c.hash.clone(), false),
        _ => {
            let Ok((hash, _)) = fsutil::hash_file_while(full, options.present) else {
                scan.problem(&path, ProblemKind::Unreadable);
                return;
            };
            // Changed while it was read?
            match fs::symlink_metadata(full) {
                Ok(after) if fsutil::stat_of(full, &after) == stat => {}
                _ => {
                    scan.wait(&path);
                    return;
                }
            }
            let now_ns = scan.started_ms.saturating_mul(1_000_000);
            let changed_ns = stat.mtime_ns.max(stat.ctime_ns);
            (hash, now_ns.abs_diff(changed_ns) < RACY_NS as u64)
        }
    };
    scan.cache.insert(
        path.clone(),
        Cached {
            stat,
            hash: hash.clone(),
            racy,
        },
    );
    scan.files.insert(
        path,
        Found::File {
            hash,
            size: stat.size,
            executable: fsutil::executable(meta).filter(|_| options.permissions),
            modified_ms,
        },
    );
}

/// Of paths differing only by case, one is synchronised: a preferred one, else the first.
fn drop_clashes(preferred: &BTreeSet<String>, scan: &mut Scan) {
    let mut by_key: HashMap<String, Vec<&String>> = HashMap::new();
    for path in scan.files.keys() {
        by_key.entry(names::path_key(path)).or_default().push(path);
    }
    let mut losers: Vec<String> = Vec::new();
    for group in by_key.values().filter(|g| g.len() > 1) {
        let winner = group
            .iter()
            .find(|p| preferred.contains(**p))
            .or_else(|| group.iter().min())
            .copied();
        losers.extend(
            group
                .iter()
                .filter(|p| Some(**p) != winner)
                .map(|p| (*p).clone()),
        );
    }
    losers.sort_by_key(|p| (names::depth(p), p.clone()));
    for loser in losers {
        if scan.files.remove(&loser).is_none() {
            continue; // inside a folder which lost
        }
        scan.files.retain(|p, _| !names::is_under(p, &loser));
        scan.problem(&loser, ProblemKind::NameClash);
    }
}
