use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pinohub_sync_protocol::hash;
#[cfg(unix)]
use pinohub_sync_protocol::rules;

use crate::transfer::While;

pub(crate) fn now_ms() -> i64 {
    ns(SystemTime::now()) / 1_000_000
}

fn ns(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
    }
}

/// Component by component: Windows does not take `/` in the long form of a path.
pub(crate) fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    path.extend(rel.split('/'));
    path
}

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
    /// The time of the last change of the content or of what is known of it, which a program which
    /// puts a file's time back does not set: Unix's status change time, NTFS's change time.
    pub ctime_ns: i64,
    /// Unix: the inode. Windows: the creation time.
    pub file_id: u64,
}

impl Stat {
    pub fn modified_ms(&self) -> i64 {
        self.mtime_ns.div_euclid(1_000_000)
    }
}

/// For the tests: on this thread, a stat tells only what every file system keeps, a file's size
/// and time: as on a FAT drive on Windows, where there is no change time, and a file which takes
/// the place of another under its name gets that one's creation time ("file system tunneling").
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

pub(crate) fn stat_of(path: &Path, meta: &Metadata) -> Stat {
    let _ = path;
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
        let created = meta.created().map(ns).unwrap_or_default();
        #[cfg(windows)]
        let changed = imp::change_time(path);
        #[cfg(not(windows))]
        let changed = None;
        Stat {
            size: meta.len(),
            mtime_ns,
            ctime_ns: changed.unwrap_or(created),
            file_id: created as u64,
        }
    }
}

/// For the tests: on this thread, storages which do not keep what is set.
#[cfg(feature = "test-support")]
pub(crate) mod storage {
    use std::cell::Cell;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Kind {
        Keeps,
        /// As FAT: every file shows 755, whatever is set.
        Fixed,
        /// The group and the others never get to write.
        NoSharedWrite,
    }

    thread_local!(static SET: Cell<Kind> = const { Cell::new(Kind::Keeps) });

    /// Ends when dropped.
    pub(crate) struct Storage;

    pub(crate) fn begin(kind: Kind) -> Storage {
        SET.set(kind);
        Storage
    }

    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) fn get() -> Kind {
        SET.get()
    }

    impl Drop for Storage {
        fn drop(&mut self) {
            SET.set(Kind::Keeps);
        }
    }
}

/// The synchronised permissions of a file ([`rules::synced_mode`]). None on a system without them.
pub(crate) fn mode(meta: &Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        #[cfg(feature = "test-support")]
        if storage::get() == storage::Kind::Fixed {
            return Some(0o755);
        }
        Some(rules::synced_mode(meta.permissions().mode()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Does nothing on a system without permissions.
pub(crate) fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        #[cfg(feature = "test-support")]
        let mode = match storage::get() {
            storage::Kind::Keeps => mode,
            storage::Kind::Fixed => return Ok(()),
            storage::Kind::NoSharedWrite => mode & !0o022,
        };
        file.set_permissions(fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (file, mode);
        Ok(())
    }
}

/// Whether the storage of `dir` keeps the permissions which are set: FAT, exFAT, and many mounts
/// of NTFS or over the network show the same for every file, whatever is set. Without that, every
/// file would seem changed here and be sent again. Tried with two values, as a storage may show
/// one of them for all.
pub(crate) fn keeps_permissions(dir: &Path) -> bool {
    if cfg!(not(unix)) || fs::create_dir_all(dir).is_err() {
        return false;
    }
    let path = dir.join(unique());
    let Ok(file) = File::create_new(&path) else {
        return false;
    };
    let kept = [0o600, 0o755].iter().all(|&wanted| {
        set_mode(&file, wanted).is_ok() && file.metadata().is_ok_and(|m| mode(&m) == Some(wanted))
    });
    let _ = fs::remove_file(&path);
    kept
}

/// None where a mounted file system shows as a link (Windows).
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

/// Sets a new file's time and permissions, and makes its content durable. `mode`: all of them;
/// None: the system's default, but for `executable`.
pub(crate) fn finish_file(
    file: &File,
    executable: bool,
    mode: Option<u32>,
    modified_ms: i64,
) -> io::Result<()> {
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
    match mode {
        // Not every file system takes every permission; the content matters.
        Some(mode) => {
            let _ = set_mode(file, mode);
        }
        None => {
            #[cfg(unix)]
            if executable {
                use std::os::unix::fs::PermissionsExt;
                let now = file.metadata()?.permissions().mode();
                set_mode(file, rules::with_execute(now, true))?;
            }
            #[cfg(not(unix))]
            let _ = executable;
        }
    }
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

/// Ends with an error once `go` says no (the storage of a large file is going).
pub(crate) fn hash_file_while(path: &Path, go: impl Fn() -> bool) -> io::Result<(String, u64)> {
    hash::hash_reader(While::new(File::open(path)?, go))
}

/// Without following a link.
pub(crate) fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Fails with `AlreadyExists` when something is at `to`.
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    imp::rename_no_replace(from, to)
}

#[cfg(windows)]
mod imp {
    use std::fs::OpenOptions;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetDiskFreeSpaceExW, GetFileInformationByHandleEx, MoveFileExW,
        FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        MOVEFILE_WRITE_THROUGH,
    };

    /// NTFS's change time, in nanoseconds since 1970. None: it cannot be asked, or the file system
    /// keeps none.
    pub(super) fn change_time(path: &Path) -> Option<i64> {
        // 100 ns steps between 1601, where Windows counts from, and 1970
        const TO_1970: i64 = 116_444_736_000_000_000;
        // Without access to the content: it opens also a file which another program holds.
        let file = OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .ok()?;
        let mut info = FILE_BASIC_INFO::default();
        // SAFETY: the handle is open, and the buffer is the structure of this class with its size.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        (ok != 0 && info.ChangeTime != 0)
            .then(|| info.ChangeTime.saturating_sub(TO_1970).saturating_mul(100))
    }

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
