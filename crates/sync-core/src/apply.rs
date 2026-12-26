//! Every change the engine makes to the local folder.
//!
//! Nothing is deleted or overwritten directly. A file which gives way is first moved to
//! `.pino-sync/aside/<hash expected>/<path>`, read again, and only moved on to the trash when it
//! still has the content which is known to be kept elsewhere; otherwise it goes back. New content
//! is moved into place only where nothing is. A process which stops anywhere leaves the file in
//! `aside`, from where [`Local::recover`] puts it back.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use pinohub_sync_protocol::exclude::Excludes;
use pinohub_sync_protocol::path as names;

use crate::fsutil::{self, join_rel};
use crate::marker;
use crate::scan::{Problem, ProblemKind};
use crate::{Observer, Step};

#[derive(Debug)]
pub(crate) enum Refused {
    /// Something in the folder is in the way.
    Blocked(ProblemKind),
    Io(io::Error),
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Refused::Io(e)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DirRemoval {
    Removed,
    /// Only excluded files are left in it.
    KeptExcluded,
    /// Something else is left in it.
    KeptContent,
}

pub(crate) struct Local<'a> {
    pub root: &'a Path,
    /// For the names of copies.
    pub device: &'a str,
    pub observer: Option<&'a Observer>,
}

/// The time in the name of a copy, in the device's time zone.
fn stamp() -> String {
    jiff::Zoned::now().strftime("%m-%d %H.%M").to_string()
}

enum Spelling {
    Exact,
    Absent,
    /// Only a name differing by case is there.
    Other,
}

fn spelling(dir: &Path, name: &str) -> io::Result<Spelling> {
    let key = names::name_key(name);
    let mut other = false;
    for entry in fs::read_dir(dir)? {
        let found = entry?.file_name();
        if found.as_os_str() == OsStr::new(name) {
            return Ok(Spelling::Exact);
        }
        other |= found.to_str().is_some_and(|f| names::name_key(f) == key);
    }
    Ok(if other {
        Spelling::Other
    } else {
        Spelling::Absent
    })
}

fn is_file(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_file()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether everything left in a folder is excluded.
fn only_excluded(dir: &Path, rel: &str, excludes: &Excludes) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            return Ok(false);
        };
        let path = names::join(Some(rel), &name);
        let kind = entry.file_type()?;
        if excludes.is_excluded(&path, kind.is_dir()) {
            continue;
        }
        let holds_excluded = kind.is_dir()
            && fs::read_dir(entry.path())?.next().is_some()
            && only_excluded(&entry.path(), &path, excludes)?;
        if !holds_excluded {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Removes the folders which are empty, `dir` included.
fn remove_empty_dirs(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_dirs(&entry.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

fn files_below(
    dir: &Path,
    rel: Option<&str>,
    found: &mut Vec<(PathBuf, String)>,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = names::join(rel, &name);
        if entry.file_type()?.is_dir() {
            files_below(&entry.path(), Some(&path), found)?;
        } else {
            found.push((entry.path(), path));
        }
    }
    Ok(())
}

impl Local<'_> {
    fn step(&self, step: Step<'_>) {
        if let Some(observer) = self.observer {
            observer(step);
        }
    }

    fn holder(&self, name: &str) -> PathBuf {
        marker::dir(self.root).join(name)
    }

    /// The place of `rel`, after checking that no link or file is on the way to it and that no
    /// name on the way differs from it only by case.
    pub fn target(&self, rel: &str) -> Result<PathBuf, Refused> {
        names::check_path(rel).map_err(|_| Refused::Blocked(ProblemKind::InvalidName))?;
        let parts: Vec<&str> = rel.split('/').collect();
        let mut path = self.root.to_path_buf();
        let mut missing = false;
        for (i, part) in parts.iter().enumerate() {
            if !missing && matches!(spelling(&path, part)?, Spelling::Other) {
                return Err(Refused::Blocked(ProblemKind::NameClash));
            }
            path.push(part);
            if missing {
                continue;
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(Refused::Blocked(ProblemKind::Link))
                }
                Ok(meta) if i + 1 < parts.len() && !meta.is_dir() => {
                    return Err(Refused::Blocked(ProblemKind::Blocked))
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => missing = true,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(path)
    }

    fn create_parents(&self, rel: &str) -> Result<(), Refused> {
        for dir in names::ancestors(rel) {
            let path = join_rel(self.root, dir);
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err(Refused::Blocked(ProblemKind::Blocked)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&path) {
                    Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
                    _ => {}
                },
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// A new empty file for content being received.
    pub fn temporary(&self) -> io::Result<(PathBuf, File)> {
        let dir = self.holder("tmp");
        fs::create_dir_all(&dir)?;
        let path = dir.join(fsutil::unique());
        let file = File::create_new(&path)?;
        Ok((path, file))
    }

    /// Moves `file` beside `rel` under the name of a copy, so that it is synchronised as a new file.
    fn keep_copy(&self, file: &Path, rel: &str) -> Result<(), Refused> {
        self.create_parents(rel)?;
        let parent = names::parent(rel);
        let stamp = stamp();
        for n in 1..1000 {
            let name = names::conflict_name(names::file_name(rel), self.device, &stamp, n);
            let to = join_rel(self.root, &names::join(parent, &name));
            match fsutil::rename_no_replace(file, &to) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                other => return Ok(other?),
            }
        }
        Err(Refused::Blocked(ProblemKind::Blocked))
    }

    fn put_back(&self, aside: &Path, target: &Path, rel: &str) -> Result<(), Refused> {
        match fsutil::rename_no_replace(aside, target) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => self.keep_copy(aside, rel),
            other => Ok(other?),
        }
    }

    /// Moves the file at `target` out of the way. None: its content is not `expected`, and it is
    /// back where it was.
    fn take_aside(
        &self,
        target: &Path,
        rel: &str,
        expected: &str,
    ) -> Result<Option<PathBuf>, Refused> {
        let aside = join_rel(&self.holder("aside").join(expected), rel);
        if let Some(parent) = aside.parent() {
            fs::create_dir_all(parent)?;
        }
        fsutil::rename_no_replace(target, &aside)?;
        match fsutil::hash_file(&aside) {
            Ok((hash, _)) if hash == expected => Ok(Some(aside)),
            _ => {
                self.put_back(&aside, target, rel)?;
                Ok(None)
            }
        }
    }

    /// Moves a file to the trash and returns where it is.
    fn discard(&self, file: &Path, rel: &str) -> Result<PathBuf, Refused> {
        let to = join_rel(&self.holder("trash").join(fsutil::unique()), rel);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fsutil::rename_no_replace(file, &to)?;
        if let Some(parent) = file.parent() {
            let _ = fs::remove_dir(parent);
        }
        Ok(to)
    }

    /// Puts the content of `from` where nothing is. False: something is there now.
    pub fn install_new(&self, from: &Path, rel: &str) -> Result<bool, Refused> {
        let target = self.target(rel)?;
        self.create_parents(rel)?;
        match fsutil::rename_no_replace(from, &target) {
            Ok(()) => {
                if let Some(parent) = target.parent() {
                    fsutil::sync_dir(parent);
                }
                self.step(Step::Installed(rel));
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Puts the content of `from` in place of the file whose content is `expected`. False: the file
    /// is not as expected; it is left as it is.
    pub fn replace(&self, from: &Path, rel: &str, expected: &str) -> Result<bool, Refused> {
        let target = self.target(rel)?;
        if !is_file(&target)? {
            return Ok(false);
        }
        self.step(Step::Replacing(rel));
        let Some(aside) = self.take_aside(&target, rel, expected)? else {
            return Ok(false);
        };
        self.step(Step::MovedAside(rel));
        if let Err(e) = fsutil::rename_no_replace(from, &target) {
            self.put_back(&aside, &target, rel)?;
            return match e.kind() {
                io::ErrorKind::AlreadyExists => Ok(false),
                _ => Err(e.into()),
            };
        }
        if let Some(parent) = target.parent() {
            fsutil::sync_dir(parent);
        }
        self.step(Step::Installed(rel));
        self.discard(&aside, rel)?;
        self.step(Step::Removed {
            path: rel,
            hash: expected,
        });
        Ok(true)
    }

    /// Removes the file whose content is `expected`: returns where it is in the trash, or None when
    /// the file is not as expected and stays.
    pub fn remove_file(&self, rel: &str, expected: &str) -> Result<Option<PathBuf>, Refused> {
        let target = self.target(rel)?;
        if !is_file(&target)? {
            return Ok(None);
        }
        self.step(Step::Removing(rel));
        let Some(aside) = self.take_aside(&target, rel, expected)? else {
            return Ok(None);
        };
        self.step(Step::MovedAside(rel));
        let trashed = self.discard(&aside, rel)?;
        self.step(Step::Removed {
            path: rel,
            hash: expected,
        });
        Ok(Some(trashed))
    }

    /// Removes a folder only if nothing is left in it.
    pub fn remove_dir(&self, rel: &str, excludes: &Excludes) -> Result<DirRemoval, Refused> {
        let target = self.target(rel)?;
        match fs::symlink_metadata(&target) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(DirRemoval::Removed),
            Err(e) => return Err(e.into()),
            Ok(meta) if !meta.is_dir() => return Ok(DirRemoval::KeptContent),
            Ok(_) => {}
        }
        self.step(Step::Removing(rel));
        match fs::remove_dir(&target) {
            Ok(()) => Ok(DirRemoval::Removed),
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {
                Ok(if only_excluded(&target, rel, excludes)? {
                    DirRemoval::KeptExcluded
                } else {
                    DirRemoval::KeptContent
                })
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn make_dir(&self, rel: &str) -> Result<bool, Refused> {
        let target = self.target(rel)?;
        self.create_parents(rel)?;
        match fs::create_dir(&target) {
            Ok(()) => {
                self.step(Step::MadeDir(rel));
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(target.is_dir()),
            Err(e) => Err(e.into()),
        }
    }

    /// Renames a file or folder to the name of a copy, to make room for the server's one of the
    /// same name. It is then synchronised as something new.
    pub fn set_aside(&self, rel: &str) -> Result<(), Refused> {
        let target = self.target(rel)?;
        self.step(Step::SettingAside(rel));
        if fsutil::exists(&target)? {
            self.keep_copy(&target, rel)?;
        }
        Ok(())
    }

    /// Deals with what a stopped process left: files moved aside go back, or, when something else
    /// is at their path now, to the trash if their content is kept elsewhere and beside it if not.
    pub fn recover(&self, problems: &mut Vec<Problem>) -> io::Result<()> {
        if let Ok(files) = fs::read_dir(self.holder("tmp")) {
            for file in files.flatten() {
                let _ = fs::remove_file(file.path());
            }
        }
        let aside = self.holder("aside");
        let dirs = match fs::read_dir(&aside) {
            Ok(dirs) => dirs,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        for dir in dirs {
            let dir = dir?;
            let expected = dir.file_name().to_string_lossy().into_owned();
            let mut files = Vec::new();
            files_below(&dir.path(), None, &mut files)?;
            for (file, rel) in files {
                let target = join_rel(self.root, &rel);
                let done = match fsutil::exists(&target)? {
                    false => self
                        .create_parents(&rel)
                        .and_then(|()| self.put_back(&file, &target, &rel)),
                    true if fsutil::hash_file(&file).is_ok_and(|(h, _)| h == expected) => {
                        self.discard(&file, &rel).map(|_| {
                            self.step(Step::Removed {
                                path: &rel,
                                hash: &expected,
                            });
                        })
                    }
                    true => self.keep_copy(&file, &rel),
                };
                if done.is_err() {
                    // it stays in `aside`, for the next cycle
                    problems.push(Problem {
                        path: rel,
                        kind: ProblemKind::Blocked,
                    });
                }
            }
            remove_empty_dirs(&dir.path());
        }
        Ok(())
    }

    /// Removes what has been in the trash for longer than `keep`.
    pub fn clean_trash(&self, keep: Duration) {
        let Ok(entries) = fs::read_dir(self.holder("trash")) else {
            return;
        };
        let oldest = fsutil::now_ms().saturating_sub(keep.as_millis() as i64);
        for entry in entries.flatten() {
            let name = entry.file_name();
            let since = name
                .to_str()
                .and_then(|n| n.split('-').next())
                .and_then(|ms| ms.parse::<i64>().ok());
            if since.is_some_and(|since| since < oldest) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}
