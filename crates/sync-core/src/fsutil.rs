//! The few things of a file system which the standard library does not give.

use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pinohub_sync_protocol::hash;

pub(crate) fn now_ms() -> i64 {
    ns(SystemTime::now()) / 1_000_000
}

fn ns(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
    }
}

/// The place of a relative path below `root`. Component by component: Windows does not take `/`
/// in the long form of a path.
pub(crate) fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    path.extend(rel.split('/'));
    path
}

/// A name no earlier call gave.
pub(crate) fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        now_ms(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// What shows that a file may have changed without reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stat {
    pub size: u64,
    pub mtime_ns: i64,
    /// Unix: the status change time, which programs cannot set. Windows: the creation time.
    pub ctime_ns: i64,
    /// Unix: the inode.
    pub file_id: u64,
}

impl Stat {
    pub fn modified_ms(&self) -> i64 {
        self.mtime_ns.div_euclid(1_000_000)
    }
}

/// For the tests: on this thread, a stat tells only what two versions of a file can share on
/// Windows, their size and time. There is no file id there, and a file which takes the place of
/// another under its name gets that one's creation time ("file system tunneling").
#[cfg(feature = "test-support")]
pub(crate) mod as_windows {
    use std::cell::Cell;

    thread_local!(static SET: Cell<bool> = const { Cell::new(false) });

    /// Ends when dropped.
    pub(crate) struct AsWindows;

    pub(crate) fn begin() -> AsWindows {
        SET.set(true);
        AsWindows
    }

    pub(super) fn is_set() -> bool {
        SET.get()
    }

    impl Drop for AsWindows {
        fn drop(&mut self) {
            SET.set(false);
        }
    }
}

pub(crate) fn stat_of(meta: &Metadata) -> Stat {
    let mtime_ns = meta.modified().map(ns).unwrap_or_default();
    #[cfg(feature = "test-support")]
    if as_windows::is_set() {
        return Stat {
            size: meta.len(),
            mtime_ns,
            ctime_ns: 0,
            file_id: 0,
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Stat {
            size: meta.len(),
            mtime_ns,
            ctime_ns: meta
                .ctime()
                .saturating_mul(1_000_000_000)
                .saturating_add(meta.ctime_nsec()),
            file_id: meta.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        Stat {
            size: meta.len(),
            mtime_ns,
            ctime_ns: meta.created().map(ns).unwrap_or_default(),
            file_id: 0,
        }
    }
}

/// The owner's execute permission: with an ACL the group's bits are its mask. None on a system
/// without the permission.
pub(crate) fn executable(meta: &Metadata) -> Option<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o100 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// The file system a folder is on. None where a mounted one shows as a link (Windows).
pub(crate) fn file_system(meta: &Metadata) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Sets a new file's time and permission, and makes its content durable.
pub(crate) fn finish_file(file: &File, executable: bool, modified_ms: i64) -> io::Result<()> {
    let offset = Duration::from_millis(modified_ms.unsigned_abs());
    let time = if modified_ms >= 0 {
        UNIX_EPOCH.checked_add(offset)
    } else {
        UNIX_EPOCH.checked_sub(offset)
    };
    if let Some(time) = time {
        // Not every file system takes every time; the content matters.
        let _ = file.set_times(fs::FileTimes::new().set_modified(time));
    }
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata()?.permissions().mode();
        file.set_permissions(fs::Permissions::from_mode(mode | ((mode & 0o444) >> 2)))?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    file.sync_all()
}

/// Gives a new content the permissions of the file it replaces, so that who can read it stays the
/// same. The execute permission follows the new content.
pub(crate) fn keep_permissions(old: &Path, new: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let (Ok(before), Ok(now)) = (fs::metadata(old), fs::metadata(new)) else {
            return;
        };
        let mut mode = before.permissions().mode() & 0o666;
        if now.permissions().mode() & 0o100 != 0 {
            mode |= (mode & 0o444) >> 2;
        }
        // Not every file system takes every permission; the content matters.
        let _ = fs::set_permissions(new, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (old, new);
}

/// Makes a rename or a new file in a folder durable.
pub(crate) fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = File::open(dir) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

pub(crate) fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    hash::hash_reader(File::open(path)?)
}

/// Whether something is at a path, without following a link.
pub(crate) fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Renames `from` to `to`, failing with `AlreadyExists` when something is at `to`.
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    imp::rename_no_replace(from, to)
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, MoveFileExW, MOVEFILE_WRITE_THROUGH,
    };

    /// A NUL-terminated name, in the form which allows more than 260 characters.
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let full = std::path::absolute(path)?;
        let mut text: Vec<u16> = full.as_os_str().encode_wide().collect();
        const VERBATIM: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
        let drive = text.get(1) == Some(&(b':' as u16));
        if drive && !text.starts_with(&VERBATIM) {
            text.splice(0..0, VERBATIM);
        }
        text.push(0);
        Ok(text)
    }

    pub(super) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (wide(from)?, wide(to)?);
        // SAFETY: both are NUL-terminated and live through the call. Without the replace flag it
        // fails when the target is there. Written through, so that the move is on the disk before
        // it is recorded.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(super) fn free_space(dir: &Path) -> io::Result<u64> {
        let dir = wide(dir)?;
        let mut free = 0;
        // SAFETY: the name is NUL-terminated; the out pointer is valid; the others may be null.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                dir.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok != 0 {
            Ok(free)
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::ffi::CString;
    use std::fs;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    fn c_path(path: &Path) -> io::Result<CString> {
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
        const RENAME_NOREPLACE: libc::c_uint = 1;
        let (from, to) = (c_path(from)?, c_path(to)?);
        // SAFETY: both are NUL-terminated and live through the call.
        let result = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                RENAME_NOREPLACE,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn exclusive(_from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOSYS))
    }

    pub(super) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
        match exclusive(from, to) {
            // Not every file system has it (Android's shared storage).
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)
                ) =>
            {
                fallback(from, to)
            }
            other => other,
        }
    }

    fn fallback(from: &Path, to: &Path) -> io::Result<()> {
        // A hard link fails when the target is there.
        if fs::symlink_metadata(from)?.is_file() {
            match fs::hard_link(from, to) {
                Ok(()) => return fs::remove_file(from),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
                Err(_) => {}
            }
        }
        // No hard links: check, then rename. Another program could create the target in between.
        if super::exists(to)? {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        fs::rename(from, to)
    }

    // The types of statvfs differ between systems.
    #[allow(clippy::unnecessary_cast)]
    pub(super) fn free_space(dir: &Path) -> io::Result<u64> {
        let dir = c_path(dir)?;
        let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: the name is NUL-terminated and the buffer is one statvfs.
        if unsafe { libc::statvfs(dir.as_ptr(), stats.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: statvfs succeeded, so it has filled the buffer.
        let stats = unsafe { stats.assume_init() };
        Ok((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
    }
}

/// The bytes this user can still write below `dir`.
pub(crate) fn free_space(dir: &Path) -> io::Result<u64> {
    imp::free_space(dir)
}

/// Whether an error is a full disk.
pub(crate) fn is_disk_full(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::StorageFull
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_never_replaces() {
        let dir = std::env::temp_dir().join(format!("pino-sync-rename-{}", unique()));
        fs::create_dir(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        fs::write(&a, "from").unwrap();
        fs::write(&b, "to").unwrap();
        let e = rename_no_replace(&a, &b).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&b).unwrap(), "to");
        fs::remove_file(&b).unwrap();
        rename_no_replace(&a, &b).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "from");
        assert!(free_space(&dir).unwrap() > 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
