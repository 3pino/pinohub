//! pinohub's settings file on a PC: `<config dir>/pinohub/config.json`. The same file the apps read for the
//! server (`tauri-plugin-pinohub`, tauri-kit): `{"schema_version":1,"server_url":"…"}`. Keys this code does
//! not know are kept as they are when it writes.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const SCHEMA_VERSION: u64 = 1;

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
    let mut map = read(dir);
    map.insert("schema_version".into(), json!(SCHEMA_VERSION));
    map.insert("beta".into(), json!(value));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("config.json.tmp");
    let body = serde_json::to_vec_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join("config.json")).map_err(|e| e.to_string())
}

pub fn beta() -> bool {
    config_dir().is_some_and(|d| beta_in(&d))
}

pub fn set_beta(value: bool) -> Result<(), String> {
    set_beta_in(&config_dir().ok_or("no config folder")?, value)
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
