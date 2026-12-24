//! Windows: the install folder on the user's PATH (`HKCU\Environment`, value `Path`).
//!
//! Only the NSIS installer hooks call this, as `<cli> __path add|remove` (not documented, not in
//! `--help`). NSIS strings are limited to 1,024 characters, so NSIS cannot edit a real PATH.
//!
//! - The value is handled as UTF-16 code units and only split at `;`, so other entries, their
//!   order, `%VARIABLES%` and the value type stay as they are.
//! - Anything unexpected (read error, non-string type, embedded NUL, a value that changed in the
//!   meantime) ends without writing.
//! - The mark (`HKCU\Software\pinohub-cli-path`: `Entry`, `Created`) records what was added. Only
//!   that entry is ever removed. A mark whose entry is gone from PATH means the user removed it,
//!   so an update does not add it again. Older installers wrote the same mark.

use std::fmt;
use std::io;

const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
/// Longest environment variable Windows accepts, including the terminating NUL.
const MAX_UNITS: usize = 32_767;
const SEPARATOR: u16 = b';' as u16;

/// A registry value as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawValue {
    pub kind: u32,
    pub data: Vec<u8>,
}

impl RawValue {
    fn string(kind: u32, units: &[u16]) -> Self {
        let data = units.iter().chain([&0]).flat_map(|u| u.to_le_bytes());
        Self {
            kind,
            data: data.collect(),
        }
    }

    /// The text without its terminating NUL. `None` if this is not a plain string.
    fn units(&self) -> Option<Vec<u16>> {
        let (pairs, odd) = self.data.as_chunks::<2>();
        if !matches!(self.kind, REG_SZ | REG_EXPAND_SZ) || !odd.is_empty() {
            return None;
        }
        let mut units: Vec<u16> = pairs.iter().map(|&b| u16::from_le_bytes(b)).collect();
        if units.last() == Some(&0) {
            units.pop();
        }
        (!units.contains(&0)).then_some(units)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub entry: Vec<u16>,
    /// `Path` did not exist before the entry was added.
    pub created: bool,
}

pub trait Store {
    fn path(&mut self) -> io::Result<Option<RawValue>>;
    fn set_path(&mut self, value: &RawValue) -> io::Result<()>;
    fn delete_path(&mut self) -> io::Result<()>;
    fn mark(&mut self) -> io::Result<Option<Mark>>;
    fn set_mark(&mut self, mark: &Mark) -> io::Result<()>;
    fn delete_mark(&mut self) -> io::Result<()>;
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// The value is not something this code can safely rewrite.
    Unexpected,
    TooLong,
    /// PATH changed between reading and writing.
    Changed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Unexpected => f.write_str("unexpected value"),
            Self::TooLong => f.write_str("too long"),
            Self::Changed => f.write_str("changed while editing"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn split(text: &[u16]) -> Vec<&[u16]> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(|&u| u == SEPARATOR).collect()
    }
}

/// Writes (or with `None` deletes) `Path`, only if it is still `expected`.
fn replace(
    store: &mut impl Store,
    expected: Option<&RawValue>,
    new: Option<&RawValue>,
) -> Result<(), Error> {
    if store.path()?.as_ref() != expected {
        return Err(Error::Changed);
    }
    match new {
        Some(value) => store.set_path(value)?,
        None => store.delete_path()?,
    }
    Ok(())
}

/// Appends `dir` to PATH. Returns whether PATH was written.
pub fn add(store: &mut impl Store, dir: &[u16]) -> Result<bool, Error> {
    if dir.is_empty() || dir.contains(&SEPARATOR) || dir.contains(&0) {
        return Err(Error::Unexpected);
    }
    let mark = store.mark()?;
    let original = store.path()?;
    let text = match &original {
        Some(value) => value.units().ok_or(Error::Unexpected)?,
        None => Vec::new(),
    };
    if split(&text).contains(&dir) {
        return Ok(false);
    }
    // We added it once and it is gone: the user removed it.
    if mark.is_some_and(|m| m.entry == dir) {
        return Ok(false);
    }
    let mut new = text;
    if !new.is_empty() {
        new.push(SEPARATOR);
    }
    new.extend_from_slice(dir);
    if new.len() + 1 > MAX_UNITS {
        return Err(Error::TooLong);
    }
    let kind = original.as_ref().map_or(REG_EXPAND_SZ, |v| v.kind);
    let new = RawValue::string(kind, &new);
    replace(store, original.as_ref(), Some(&new))?;
    let mark = Mark {
        entry: dir.to_vec(),
        created: original.is_none(),
    };
    if let Err(e) = store.set_mark(&mark) {
        // Without the mark the entry could never be removed: put PATH back.
        replace(store, Some(&new), original.as_ref())?;
        return Err(e.into());
    }
    Ok(true)
}

/// Removes the entry recorded by the mark. Returns whether PATH was written.
pub fn remove(store: &mut impl Store) -> Result<bool, Error> {
    let Some(mark) = store.mark()? else {
        return Ok(false);
    };
    let Some(original) = store.path()? else {
        store.delete_mark()?;
        return Ok(false);
    };
    let text = original.units().ok_or(Error::Unexpected)?;
    let mut entries = split(&text);
    let Some(at) = entries.iter().rposition(|e| *e == mark.entry) else {
        store.delete_mark()?;
        return Ok(false);
    };
    entries.remove(at);
    let new = entries.join(&SEPARATOR);
    let new = (!(new.is_empty() && mark.created)).then(|| RawValue::string(original.kind, &new));
    replace(store, Some(&original), new.as_ref())?;
    store.delete_mark()?;
    Ok(true)
}

#[cfg(windows)]
mod win {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::os::windows::ffi::OsStrExt as _;
    use std::process::ExitCode;
    use std::ptr::{null, null_mut};
    use std::sync::mpsc;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };

    use super::{Mark, RawValue, Store, REG_SZ};

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain([0]).collect()
    }

    fn check(code: u32) -> io::Result<()> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code as i32))
        }
    }

    /// A missing key or value is not an error.
    fn missing_ok(code: u32) -> io::Result<()> {
        if code == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(code)
        }
    }

    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by us and is closed once.
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn open(subkey: &str, access: u32) -> io::Result<Option<Key>> {
        let subkey = wide(subkey);
        let mut key = null_mut();
        // SAFETY: `subkey` is NUL-terminated and `key` receives the handle.
        let code =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, access, &mut key) };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(code)?;
        Ok(Some(Key(key)))
    }

    fn create(subkey: &str) -> io::Result<Key> {
        let subkey = wide(subkey);
        let mut key = null_mut();
        // SAFETY: `subkey` is NUL-terminated and `key` receives the handle.
        check(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            )
        })?;
        Ok(Key(key))
    }

    fn read(subkey: &str, name: &str) -> io::Result<Option<RawValue>> {
        let Some(key) = open(subkey, KEY_QUERY_VALUE)? else {
            return Ok(None);
        };
        let name = wide(name);
        let (mut kind, mut size) = (0, 0);
        // SAFETY: a null buffer asks only for the type and the size in bytes.
        let code = unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                null(),
                &mut kind,
                null_mut(),
                &mut size,
            )
        };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(code)?;
        let mut data = vec![0; size as usize];
        // SAFETY: `data` has `size` bytes. A value that grew meanwhile fails with ERROR_MORE_DATA.
        check(unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut size,
            )
        })?;
        data.truncate(size as usize);
        Ok(Some(RawValue { kind, data }))
    }

    fn write(subkey: &str, name: &str, value: &RawValue) -> io::Result<()> {
        let key = create(subkey)?;
        let name = wide(name);
        let size = u32::try_from(value.data.len()).map_err(io::Error::other)?;
        // SAFETY: `value.data` has `size` bytes.
        check(unsafe {
            RegSetValueExW(
                key.0,
                name.as_ptr(),
                0,
                value.kind,
                value.data.as_ptr(),
                size,
            )
        })
    }

    pub struct Registry {
        pub environment: String,
        pub mark: String,
    }

    impl Store for Registry {
        fn path(&mut self) -> io::Result<Option<RawValue>> {
            read(&self.environment, "Path")
        }

        fn set_path(&mut self, value: &RawValue) -> io::Result<()> {
            write(&self.environment, "Path", value)
        }

        fn delete_path(&mut self) -> io::Result<()> {
            let Some(key) = open(&self.environment, KEY_SET_VALUE)? else {
                return Ok(());
            };
            let name = wide("Path");
            // SAFETY: `name` is NUL-terminated.
            missing_ok(unsafe { RegDeleteValueW(key.0, name.as_ptr()) })
        }

        fn mark(&mut self) -> io::Result<Option<Mark>> {
            let Some(entry) = read(&self.mark, "Entry")? else {
                return Ok(None);
            };
            let entry = entry
                .units()
                .ok_or_else(|| io::Error::other("unexpected mark"))?;
            let created = read(&self.mark, "Created")?
                .and_then(|v| v.units())
                .is_some_and(|v| v == [u16::from(b'1')]);
            Ok(Some(Mark { entry, created }))
        }

        fn set_mark(&mut self, mark: &Mark) -> io::Result<()> {
            let created = [u16::from(if mark.created { b'1' } else { b'0' })];
            write(&self.mark, "Created", &RawValue::string(REG_SZ, &created))?;
            write(&self.mark, "Entry", &RawValue::string(REG_SZ, &mark.entry))
        }

        fn delete_mark(&mut self) -> io::Result<()> {
            let subkey = wide(&self.mark);
            // SAFETY: `subkey` is NUL-terminated.
            missing_ok(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, subkey.as_ptr()) })
        }
    }

    /// Tells running programs (Explorer) that the environment changed. Waits 5 seconds at most.
    fn broadcast() {
        let (done, wait) = mpsc::channel();
        std::thread::spawn(move || {
            let name = wide("Environment");
            // SAFETY: `name` outlives the call; the result pointer may be null.
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    name.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    1000,
                    null_mut(),
                )
            };
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(5));
    }

    /// `__path add` adds the folder of this executable; `__path remove` takes it off again.
    pub fn run(action: Option<&OsString>) -> ExitCode {
        let mut registry = Registry {
            environment: "Environment".into(),
            // Named after the app, not the command: installed versions wrote this key.
            mark: r"Software\pinohub-cli-path".into(),
        };
        let result = match action.and_then(|a| a.to_str()) {
            Some("add") => match std::env::current_exe().ok().and_then(|exe| {
                let dir = exe.parent()?.as_os_str();
                Some(dir.encode_wide().collect::<Vec<u16>>())
            }) {
                Some(dir) => super::add(&mut registry, &dir),
                None => return ExitCode::FAILURE,
            },
            Some("remove") => super::remove(&mut registry),
            _ => return ExitCode::from(2),
        };
        match result {
            Ok(changed) => {
                if changed {
                    broadcast();
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("PATH: {e}");
                ExitCode::FAILURE
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::{add, remove, REG_EXPAND_SZ};
        use super::*;

        /// The real registry, on keys of our own.
        #[test]
        fn round_trips_a_long_value_in_the_registry() {
            let base = format!(r"Software\cli-path-test-{}", std::process::id());
            let mut registry = Registry {
                environment: format!(r"{base}\Environment"),
                mark: format!(r"{base}\Mark"),
            };
            let long: Vec<u16> = r"%USERPROFILE%\bin;".repeat(600).encode_utf16().collect();
            let original = RawValue::string(REG_EXPAND_SZ, &long);
            registry.set_path(&original).unwrap();
            let dir: Vec<u16> = r"C:\Users\テスト\app".encode_utf16().collect();

            assert!(add(&mut registry, &dir).unwrap());
            assert_eq!(registry.mark().unwrap().unwrap().entry, dir);
            assert!(remove(&mut registry).unwrap());
            assert_eq!(registry.path().unwrap(), Some(original));
            assert_eq!(registry.mark().unwrap(), None);

            registry.delete_path().unwrap();
            assert_eq!(registry.path().unwrap(), None);
            for subkey in [&registry.environment, &base] {
                let subkey = wide(subkey);
                // SAFETY: `subkey` is NUL-terminated.
                unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, subkey.as_ptr()) };
            }
        }
    }
}

#[cfg(windows)]
pub use win::run;

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = r"C:\Users\a\AppData\Local\app";

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn value(kind: u32, s: &str) -> RawValue {
        RawValue::string(kind, &units(s))
    }

    #[derive(Default)]
    struct Fake {
        path: Option<RawValue>,
        mark: Option<Mark>,
        writes: usize,
        fail_read: bool,
        fail_set_path: bool,
        fail_set_mark: bool,
        /// Another program writes this before our second read.
        intrude: Option<RawValue>,
        reads: usize,
    }

    fn fail() -> io::Error {
        io::Error::other("injected")
    }

    impl Store for Fake {
        fn path(&mut self) -> io::Result<Option<RawValue>> {
            if self.fail_read {
                return Err(fail());
            }
            self.reads += 1;
            if self.reads == 2 && self.intrude.is_some() {
                self.path = self.intrude.take();
            }
            Ok(self.path.clone())
        }
        fn set_path(&mut self, value: &RawValue) -> io::Result<()> {
            if self.fail_set_path {
                return Err(fail());
            }
            self.writes += 1;
            self.path = Some(value.clone());
            Ok(())
        }
        fn delete_path(&mut self) -> io::Result<()> {
            self.writes += 1;
            self.path = None;
            Ok(())
        }
        fn mark(&mut self) -> io::Result<Option<Mark>> {
            Ok(self.mark.clone())
        }
        fn set_mark(&mut self, mark: &Mark) -> io::Result<()> {
            if self.fail_set_mark {
                return Err(fail());
            }
            self.mark = Some(mark.clone());
            Ok(())
        }
        fn delete_mark(&mut self) -> io::Result<()> {
            self.mark = None;
            Ok(())
        }
    }

    fn with(path: Option<RawValue>) -> Fake {
        Fake {
            path,
            ..Fake::default()
        }
    }

    /// A PATH of exactly `len` characters.
    fn long(len: usize) -> String {
        r"C:\tools\bin;".chars().cycle().take(len).collect()
    }

    fn round_trip(original: Option<RawValue>) {
        let mut store = with(original.clone());
        assert!(add(&mut store, &units(DIR)).unwrap());
        let added = store.path.clone().unwrap();
        assert_eq!(
            added.kind,
            original.as_ref().map_or(REG_EXPAND_SZ, |v| v.kind)
        );
        let text = String::from_utf16(&added.units().unwrap()).unwrap();
        let before = original
            .as_ref()
            .map(|v| String::from_utf16(&v.units().unwrap()).unwrap())
            .unwrap_or_default();
        if before.is_empty() {
            assert_eq!(text, DIR);
        } else {
            assert_eq!(text, format!("{before};{DIR}"));
        }
        assert!(remove(&mut store).unwrap());
        assert_eq!(store.path, original);
        assert_eq!(store.mark, None);
    }

    #[test]
    fn adds_and_restores_any_length_and_shape() {
        for len in [824, 2_000, 2_732, 3_000, 9_225, 30_000] {
            round_trip(Some(value(REG_EXPAND_SZ, &long(len))));
            round_trip(Some(value(REG_SZ, &long(len))));
        }
        round_trip(None);
        for text in [
            "",
            ";",
            r"C:\a;",
            r"C:\a;;C:\b;;",
            r"%USERPROFILE%\bin;C:\日本語",
            r#""C:\a;b";C:\c"#,
        ] {
            round_trip(Some(value(REG_EXPAND_SZ, text)));
            round_trip(Some(value(REG_SZ, text)));
        }
    }

    #[test]
    fn keeps_an_unpaired_surrogate_as_it_is() {
        let original = RawValue::string(REG_SZ, &[u16::from(b'a'), 0xd800]);
        let mut store = with(Some(original.clone()));
        assert!(add(&mut store, &units(DIR)).unwrap());
        assert!(remove(&mut store).unwrap());
        assert_eq!(store.path, Some(original));
    }

    #[test]
    fn does_not_add_an_entry_that_is_there() {
        let mut store = with(Some(value(REG_SZ, &format!("{DIR};C:\\a"))));
        assert!(!add(&mut store, &units(DIR)).unwrap());
        assert!(!remove(&mut store).unwrap());
        assert_eq!(store.writes, 0);
        assert_eq!(store.mark, None);
    }

    #[test]
    fn only_an_exact_match_counts() {
        for other in [format!("{DIR}\\"), DIR.to_lowercase()] {
            let original = value(REG_SZ, &other);
            let mut store = with(Some(original.clone()));
            assert!(add(&mut store, &units(DIR)).unwrap());
            assert!(remove(&mut store).unwrap());
            assert_eq!(store.path, Some(original));
        }
    }

    #[test]
    fn does_not_add_again_what_the_user_removed() {
        let mut store = with(Some(value(REG_SZ, r"C:\a")));
        assert!(add(&mut store, &units(DIR)).unwrap());
        store.path = Some(value(REG_SZ, r"C:\a"));
        assert!(!add(&mut store, &units(DIR)).unwrap());
        assert_eq!(store.path, Some(value(REG_SZ, r"C:\a")));
        // The uninstaller forgets the mark, so a later install adds again.
        assert!(!remove(&mut store).unwrap());
        assert!(add(&mut store, &units(DIR)).unwrap());
    }

    #[test]
    fn adds_the_new_folder_when_the_install_moved() {
        let mut store = with(Some(value(REG_SZ, r"C:\a")));
        assert!(add(&mut store, &units(r"C:\old")).unwrap());
        assert!(add(&mut store, &units(DIR)).unwrap());
        assert_eq!(store.mark.as_ref().unwrap().entry, units(DIR));
    }

    #[test]
    fn removes_only_one_entry_and_keeps_later_ones() {
        let mut store = with(Some(value(REG_SZ, r"C:\a")));
        assert!(add(&mut store, &units(DIR)).unwrap());
        store.path = Some(value(REG_SZ, &format!("{DIR};C:\\a;{DIR};C:\\later")));
        assert!(remove(&mut store).unwrap());
        assert_eq!(
            store.path,
            Some(value(REG_SZ, &format!("{DIR};C:\\a;C:\\later")))
        );
    }

    #[test]
    fn accepts_the_mark_of_the_nsis_hooks() {
        let mut store = with(Some(value(REG_EXPAND_SZ, DIR)));
        store.mark = Some(Mark {
            entry: units(DIR),
            created: true,
        });
        assert!(!add(&mut store, &units(DIR)).unwrap());
        assert!(remove(&mut store).unwrap());
        assert_eq!(store.path, None);
    }

    #[test]
    fn writes_nothing_for_unexpected_values() {
        let odd = RawValue {
            kind: REG_SZ,
            data: vec![b'a', 0, b'b'],
        };
        let embedded_nul = RawValue::string(REG_SZ, &[u16::from(b'a'), 0, u16::from(b'b')]);
        // REG_BINARY and REG_MULTI_SZ
        for bad in [odd, embedded_nul, value(3, "a"), value(7, "a")] {
            let mut store = with(Some(bad.clone()));
            assert!(matches!(
                add(&mut store, &units(DIR)),
                Err(Error::Unexpected)
            ));
            store.mark = Some(Mark {
                entry: units(DIR),
                created: true,
            });
            assert!(matches!(remove(&mut store), Err(Error::Unexpected)));
            assert_eq!(store.path, Some(bad));
            assert_eq!(store.writes, 0);
        }
        let mut store = with(None);
        for dir in ["", r"C:\a;b"] {
            assert!(add(&mut store, &units(dir)).is_err());
        }
        assert_eq!(store.writes, 0);
    }

    #[test]
    fn stops_at_the_windows_limit() {
        // `;` + DIR + NUL still fits exactly.
        let fits = MAX_UNITS - DIR.len() - 2;
        round_trip(Some(value(REG_SZ, &long(fits))));
        let mut store = with(Some(value(REG_SZ, &long(fits + 1))));
        assert!(matches!(add(&mut store, &units(DIR)), Err(Error::TooLong)));
        assert_eq!(store.writes, 0);
    }

    #[test]
    fn failures_leave_path_as_it_was() {
        let original = value(REG_EXPAND_SZ, &long(2_732));

        let mut store = with(Some(original.clone()));
        store.fail_read = true;
        assert!(add(&mut store, &units(DIR)).is_err());
        assert_eq!(store.writes, 0);

        let mut store = with(Some(original.clone()));
        store.fail_set_path = true;
        assert!(add(&mut store, &units(DIR)).is_err());
        assert_eq!((store.path, store.mark), (Some(original.clone()), None));

        // The mark cannot be written: the entry is taken off again.
        for before in [Some(original.clone()), None] {
            let mut store = with(before.clone());
            store.fail_set_mark = true;
            assert!(add(&mut store, &units(DIR)).is_err());
            assert_eq!((store.path, store.mark), (before, None));
        }

        let other = value(REG_SZ, r"C:\written-by-another-program");
        let mut store = with(Some(original.clone()));
        store.intrude = Some(other.clone());
        assert!(matches!(add(&mut store, &units(DIR)), Err(Error::Changed)));
        assert_eq!((store.writes, store.path), (0, Some(other.clone())));

        // Removal: the mark stays, so it can be tried again.
        let mut store = with(Some(original.clone()));
        assert!(add(&mut store, &units(DIR)).unwrap());
        store.fail_set_path = true;
        assert!(remove(&mut store).is_err());
        assert!(store.mark.is_some());
        store.fail_set_path = false;
        store.reads = 0;
        store.intrude = Some(other.clone());
        assert!(matches!(remove(&mut store), Err(Error::Changed)));
        assert_eq!(store.path, Some(other));
        assert!(store.mark.is_some());
    }
}
