//! pinohub's settings file on a PC: `<config dir>/pinohub/config.json`. The same file the apps read for the
//! server (`tauri-plugin-pinohub`, tauri-kit): `{"schema_version":1,"server_url":"…"}`. Keys this code does
//! not know are kept as they are when it writes.

use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const SCHEMA_VERSION: u64 = 1;
// Commands for different sections can arrive together. Serialize the read-modify-write, not just the rename.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// The folder pinohub keeps its config in (`PINOHUB_CONFIG_DIR`, an absolute path, replaces it; same as tauri-kit).
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PINOHUB_CONFIG_DIR").map(PathBuf::from) {
        return dir.is_absolute().then_some(dir);
    }
    dirs::config_dir().map(|d| d.join("pinohub"))
}

fn read(dir: &Path) -> Map<String, Value> {
    std::fs::read(dir.join("config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

/// Whether pre-releases count as the latest.
pub fn beta_in(dir: &Path) -> bool {
    read(dir)
        .get("beta")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn set_beta_in(dir: &Path, value: bool) -> Result<(), String> {
    update(dir, |map| {
        map.insert("beta".into(), json!(value));
    })
}

/// 3pino Works Server (`http://host:8100`); empty: none. The apps read the same key.
pub fn server_url_in(dir: &Path) -> String {
    read(dir)
        .get("server_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

pub fn set_server_url_in(dir: &Path, url: &str) -> Result<(), String> {
    update(dir, |map| {
        map.insert("server_url".into(), json!(url));
    })
}

/// Whether the first-run setup is over: it was finished, or the server was set already (a version before it).
pub fn onboarded_in(dir: &Path) -> bool {
    let map = read(dir);
    map.get("onboarded")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            map.get("server_url")
                .and_then(Value::as_str)
                .is_some_and(|url| !url.is_empty())
        })
}

pub fn set_onboarded_in(dir: &Path, value: bool) -> Result<(), String> {
    update(dir, |map| {
        map.insert("onboarded".into(), json!(value));
    })
}

/// A key of the file as it is (a section of its own, like the tunnel's options); `None` when there is none.
pub fn section_in(dir: &Path, key: &str) -> Option<Value> {
    read(dir).get(key).cloned()
}

pub fn set_section_in(dir: &Path, key: &str, value: Value) -> Result<(), String> {
    update(dir, |map| {
        map.insert(key.into(), value);
    })
}

/// This PC's ID for the server (made once: 32 characters of `A-Za-z0-9_-`, like Android's).
pub fn device_id_in(dir: &Path, make: impl FnOnce() -> String) -> Result<String, String> {
    if let Some(id) = read(dir).get("device_id").and_then(Value::as_str) {
        if !id.is_empty() {
            return Ok(id.to_owned());
        }
    }
    let id = make();
    update(dir, |map| {
        map.insert("device_id".into(), json!(id));
    })?;
    Ok(id)
}

/// Records that this version has started, and says whether the last start was another version (or the
/// file did not know one yet): the first start after an update (or after the first install of a version that
/// records this).
pub fn first_start_of_version_in(dir: &Path, current: &str) -> bool {
    if read(dir).get("started_version").and_then(Value::as_str) == Some(current) {
        return false;
    }
    let _ = update(dir, |map| {
        map.insert("started_version".into(), json!(current));
    });
    true
}

/// Whether the user turned the start at login on (kept here too: an update can lose the OS's entry, see `autostart.rs`).
pub fn autostart_wanted_in(dir: &Path) -> bool {
    read(dir)
        .get("autostart")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn set_autostart_wanted_in(dir: &Path, value: bool) -> Result<(), String> {
    update(dir, |map| {
        map.insert("autostart".into(), json!(value));
    })
}

/// Whether the last start was another version (or the file did not know one). Does not record anything: that is
/// [`first_start_of_version_in`], later in the start.
pub fn started_other_version_in(dir: &Path, current: &str) -> bool {
    read(dir).get("started_version").and_then(Value::as_str) != Some(current)
}

/// Rewrites the file with `change` applied, keeping every key it does not touch.
fn update(dir: &Path, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let _guard = WRITE_LOCK.lock().map_err(|e| e.to_string())?;
    let mut map = read(dir);
    map.insert("schema_version".into(), json!(SCHEMA_VERSION));
    change(&mut map);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("config.json.tmp");
    let body = serde_json::to_vec_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    // Discard a temp file left by a crash before creating a private one (also holds the tailnet auth key).
    match std::fs::remove_file(&tmp) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.to_string()),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&tmp)
        .and_then(|mut file| file.write_all(&body))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join("config.json")).map_err(|e| e.to_string())
}

pub fn beta() -> bool {
    config_dir().is_some_and(|d| beta_in(&d))
}

pub fn autostart_wanted() -> bool {
    config_dir().is_some_and(|d| autostart_wanted_in(&d))
}

pub fn set_autostart_wanted(value: bool) -> Result<(), String> {
    set_autostart_wanted_in(&config_dir().ok_or("no config folder")?, value)
}

pub fn started_other_version(current: &str) -> bool {
    config_dir().is_some_and(|d| started_other_version_in(&d, current))
}

pub fn onboarded() -> bool {
    config_dir().is_some_and(|d| onboarded_in(&d))
}

pub fn set_onboarded(value: bool) -> Result<(), String> {
    set_onboarded_in(&config_dir().ok_or("no config folder")?, value)
}

pub fn set_beta(value: bool) -> Result<(), String> {
    set_beta_in(&config_dir().ok_or("no config folder")?, value)
}

pub fn server_url() -> String {
    config_dir().map(|d| server_url_in(&d)).unwrap_or_default()
}

pub fn set_server_url(url: &str) -> Result<(), String> {
    set_server_url_in(&config_dir().ok_or("no config folder")?, url)
}

pub fn section(key: &str) -> Option<Value> {
    config_dir().and_then(|d| section_in(&d, key))
}

pub fn set_section(key: &str, value: Value) -> Result<(), String> {
    set_section_in(&config_dir().ok_or("no config folder")?, key, value)
}

pub fn device_id(make: impl FnOnce() -> String) -> Result<String, String> {
    device_id_in(&config_dir().ok_or("no config folder")?, make)
}

/// See [`first_start_of_version_in`]. `false` when there is no config folder.
pub fn first_start_of_version(current: &str) -> bool {
    config_dir().is_some_and(|d| first_start_of_version_in(&d, current))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pinohub-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_first_start_of_a_version_is_told_once_and_other_keys_survive() {
        let dir = temp("started");
        set_server_url_in(&dir, "http://s:8100").unwrap();
        assert!(first_start_of_version_in(&dir, "0.3.9"));
        assert!(!first_start_of_version_in(&dir, "0.3.9"));
        assert!(first_start_of_version_in(&dir, "0.3.10"));
        assert!(!first_start_of_version_in(&dir, "0.3.10"));
        assert_eq!(server_url_in(&dir), "http://s:8100");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_wish_to_start_at_login_and_the_version_check_do_not_disturb_each_other() {
        let dir = temp("autostart");
        assert!(!autostart_wanted_in(&dir));
        assert!(started_other_version_in(&dir, "0.3.11"));
        set_autostart_wanted_in(&dir, true).unwrap();
        assert!(autostart_wanted_in(&dir));
        // Asking does not record the version: the first start of it is still told later
        assert!(started_other_version_in(&dir, "0.3.11"));
        assert!(first_start_of_version_in(&dir, "0.3.11"));
        assert!(!started_other_version_in(&dir, "0.3.11"));
        assert!(started_other_version_in(&dir, "0.3.12"));
        assert!(autostart_wanted_in(&dir));
        set_autostart_wanted_in(&dir, false).unwrap();
        assert!(!autostart_wanted_in(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_first_run_setup_is_over_when_finished_or_the_server_is_set() {
        let dir = temp("onboarded");
        assert!(!onboarded_in(&dir));
        set_onboarded_in(&dir, true).unwrap();
        assert!(onboarded_in(&dir));
        set_onboarded_in(&dir, false).unwrap();
        assert!(!onboarded_in(&dir));
        // Saving a server during setup is not the same as finishing setup.
        set_server_url_in(&dir, "http://s:8100").unwrap();
        assert!(!onboarded_in(&dir));
        // An older install with a server and no onboarding flag skips setup.
        update(&dir, |map| {
            map.remove("onboarded");
        })
        .unwrap();
        assert!(onboarded_in(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn beta_is_off_until_set_and_other_keys_survive() {
        let dir = temp("beta");
        assert!(!beta_in(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            r#"{"schema_version":1,"server_url":"http://s:8100"}"#,
        )
        .unwrap();
        assert!(!beta_in(&dir));
        set_beta_in(&dir, true).unwrap();
        assert!(beta_in(&dir));
        let v: Value =
            serde_json::from_slice(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(v["server_url"], "http://s:8100");
        set_beta_in(&dir, false).unwrap();
        assert!(!beta_in(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_server_and_the_device_id_keep_the_other_keys() {
        let dir = temp("server");
        assert_eq!(server_url_in(&dir), "");
        set_beta_in(&dir, true).unwrap();
        set_server_url_in(&dir, "http://s:8100").unwrap();
        assert_eq!(server_url_in(&dir), "http://s:8100");
        assert!(beta_in(&dir));
        let id = device_id_in(&dir, || "first".into()).unwrap();
        assert_eq!(id, "first");
        // Made once: the second maker is not used
        assert_eq!(device_id_in(&dir, || "second".into()).unwrap(), "first");
        let v: Value =
            serde_json::from_slice(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(v["schema_version"], 1);
        assert_eq!(v["server_url"], "http://s:8100");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parallel_section_writes_do_not_lose_settings() {
        let dir = temp("parallel");
        std::thread::scope(|scope| {
            for key in ["beta", "autostart", "onboarded", "tunnel"] {
                let dir = &dir;
                scope.spawn(move || set_section_in(dir, key, json!(key)).unwrap());
            }
        });
        let saved = read(&dir);
        for key in ["beta", "autostart", "onboarded", "tunnel"] {
            assert_eq!(saved.get(key), Some(&json!(key)));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("config.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_file_reads_as_default() {
        let dir = temp("broken");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), "not json").unwrap();
        assert!(!beta_in(&dir));
        set_beta_in(&dir, true).unwrap();
        assert!(beta_in(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
