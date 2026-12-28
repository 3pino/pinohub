//! Pinohub's settings on a PC, in the folders `data::layout` gives (development/data.md).
//!
//! Unified folder:
//! - `settings.jsonc`: what the user may edit: `server_url`, `beta`, `onboarded`, `tunnel` (`hostname`, `controlUrl`)
//!   and `display`. Comments stay. A file that cannot be read is not written over, and the values last read stay in use.
//! - `secrets/tunnel-auth.json`: the tailnet auth key
//! - `local/device.json`: `device_id`, `started_version`, `autostart`, `tailnet_name` (`device_name.rs`)
//! - `local/state.json`: the approval notice, the settings as last read, and a digest of each of the old file's
//!   values as last seen or written
//!
//! Old folder: `config.json` holds all of it (the versions before, and a run whose move did not work). The older apps
//! read `server_url` there, so a change of it is written there too (`tauri-plugin-pinohub` reads both). An older
//! version run after the move writes that file only: what it changed is taken over at the next start.

use super::{Layout, Roots};
use crate::server::normalize_server;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use tauri_kit::app_paths::{
    self,
    fs::WriteIfUnchanged,
    jsonc::{self, JsoncError},
    AppPaths,
};

const SCHEMA_VERSION: u64 = 1;
/// The folder of the tailnet's state among the secrets.
pub(crate) const TAILSCALE_STATE: &str = "tailscale-state";
/// The key of the old node's state among the digests.
pub(super) const TAILNET: &str = "tailscaled.state";
const AUTH_FILE: &str = "tunnel-auth.json";
const SERVER: &str = "server_url";
const TUNNEL: &str = "tunnel";
const AUTH_KEY: &str = "authKey";
/// The keys of settings.jsonc.
const SETTING_KEYS: [&str; 5] = [SERVER, "beta", "onboarded", TUNNEL, "display"];
/// Keys of `local/state.json`: what the last notification about the administrator rights was for, the digests of
/// the old folder's values, the settings as last read, and how installs ended that the screen has not shown yet
/// (`installNotices`: as the versions before kept it).
const NOTICE: &str = "tunnelNotice";
const INSTALL_NOTICES: &str = "installNotices";
const INSTALL_RESULTS: &str = "installResults";
const LEGACY: &str = "legacy";
const LAST: &str = "settings";
/// The old config.json's values that an older version can change, besides the tunnel's choices.
const TAKEN_OVER: [&str; 6] = [
    SERVER,
    "beta",
    "onboarded",
    "display",
    "autostart",
    "started_version",
];
/// The tunnel's choices, each compared by itself: a change of one does not bring back old values of the others.
const TUNNEL_CHOICES: [&str; 3] = ["hostname", AUTH_KEY, "controlUrl"];

/// What the screen is told when settings.jsonc cannot be read.
const UNREADABLE: &str = "設定ファイルを読み込めません";
const NO_FOLDER: &str = "no config folder";

// Commands can arrive together. Serialize each read-modify-write, not just the rename.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------------------------- the files

/// A file that holds a JSON object; `None` when there is none, or it is empty. The error does not quote the content
/// (it can hold the auth key).
pub(super) fn read_object(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) if bytes.trim_ascii().is_empty() => return Ok(None),
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        _ => Err(format!("{} is not a JSON object", path.display())),
    }
}

fn json_bytes(map: &Map<String, Value>) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(map).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// Atomically; a new file is the user's only (`0600`), an old one keeps its permissions.
fn write_object(path: &Path, map: &Map<String, Value>) -> Result<(), String> {
    app_paths::fs::atomic_write(path, &json_bytes(map))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn old_config(roots: &Roots) -> PathBuf {
    roots.config.join("config.json")
}

/// The old config.json (one that cannot be read reads as empty).
fn old_values(roots: &Roots) -> Map<String, Value> {
    read_object(&old_config(roots))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Rewrites the old config.json with `change` applied, keeping every key it does not touch. A file that cannot be read
/// is not written over. The caller holds the lock.
fn write_old(roots: &Roots, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let path = old_config(roots);
    let mut map = read_object(&path)
        .map_err(|e| {
            crate::diag::warn("data", &e);
            UNREADABLE.to_owned()
        })?
        .unwrap_or_default();
    map.insert("schema_version".into(), json!(SCHEMA_VERSION));
    change(&mut map);
    write_object(&path, &map)
}

/// `local/state.json` (one that cannot be read is started over: it holds nothing the user set).
fn state(app: &AppPaths) -> Map<String, Value> {
    read_object(&app.state_json())
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn write_state(app: &AppPaths, map: &Map<String, Value>) {
    if let Err(e) = write_object(&app.state_json(), map) {
        crate::diag::warn("data", &e);
    }
}

/// A SHA-256, so that no secret is repeated in `local/`.
pub(super) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn value_digest(value: Option<&Value>) -> String {
    digest(&serde_json::to_vec(&value).unwrap_or_default())
}

/// The digest of the old folder's `key` as last seen or written; `None` when that is not known.
pub(super) fn seen(app: &AppPaths, key: &str) -> Option<String> {
    state(app)
        .get(LEGACY)?
        .get(key)?
        .as_str()
        .map(str::to_owned)
}

pub(super) fn set_seen(app: &AppPaths, key: &str, digest: String) {
    let mut state = state(app);
    let mut legacy = match state.remove(LEGACY) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    legacy.insert(key.into(), json!(digest));
    state.insert(LEGACY.into(), Value::Object(legacy));
    write_state(app, &state);
}

/// `local/device.json`. A broken one is set aside and started over, or each start would be a new device.
fn device(app: &AppPaths) -> Result<Map<String, Value>, String> {
    let path = app.device_json();
    match read_object(&path) {
        Ok(map) => Ok(map.unwrap_or_default()),
        Err(e) if std::fs::read(&path).is_ok() => {
            crate::diag::warn("data", &format!("{e}; it is set aside"));
            std::fs::rename(&path, path.with_extension("json.broken"))
                .map_err(|e| e.to_string())?;
            Ok(Map::new())
        }
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------------------------- settings.jsonc

enum File {
    Values(Map<String, Value>),
    Missing,
    /// Why it cannot be read (without its content).
    Broken(String),
}

fn read_file(path: &Path) -> File {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return File::Missing,
        Err(e) => return File::Broken(e.to_string()),
    };
    match jsonc::parse_value(&bytes) {
        Ok(Value::Object(map)) => File::Values(map),
        Ok(_) => File::Broken("not a JSON object".into()),
        Err(e) => File::Broken(e.to_string()),
    }
}

/// An `http` or `https` address, or empty: what the other apps read too.
fn is_address(url: &str) -> bool {
    let url = url.trim();
    let web = url.starts_with("http://") || url.starts_with("https://");
    url.is_empty() || (web && normalize_server(url).is_some())
}

/// Whether the value is one the key can have.
fn valid(key: &str, value: &Value) -> bool {
    match key {
        SERVER => value.as_str().is_some_and(is_address),
        "beta" | "onboarded" => value.is_boolean(),
        TUNNEL => value.as_object().is_some_and(|tunnel| {
            let url = tunnel.get("controlUrl").map_or(Some(""), Value::as_str);
            tunnel.get("hostname").is_none_or(Value::is_string)
                && url.is_some_and(|url| {
                    let url = url.trim();
                    url.is_empty() || url.starts_with("http://") || url.starts_with("https://")
                })
        }),
        "display" => value.as_object().is_some_and(|display| {
            ["scale", "hz", "fps"]
                .iter()
                .all(|k| display.get(*k).is_none_or(Value::is_u64))
        }),
        _ => true,
    }
}

/// The settings in use.
struct Settings {
    values: Map<String, Value>,
    /// What is wrong with the file.
    problem: Option<String>,
}

/// The file's values. For a key with a value it cannot have, and when the file is not there or cannot be read, what was
/// last read. The auth key is never among them.
fn settings(app: &AppPaths) -> Settings {
    let last = || match state(app).remove(LAST) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let mut settings = match read_file(&app.settings_jsonc()) {
        File::Values(mut values) => {
            let mut problem = None;
            for key in SETTING_KEYS {
                if values.get(key).is_some_and(|v| !valid(key, v)) {
                    problem = Some(format!("{key} has a value it cannot have"));
                    match last().remove(key) {
                        Some(value) => values.insert(key.into(), value),
                        None => values.remove(key),
                    };
                }
            }
            Settings { values, problem }
        }
        File::Missing => Settings {
            values: last(),
            problem: None,
        },
        File::Broken(why) => Settings {
            values: last(),
            problem: Some(why),
        },
    };
    if let Some(tunnel) = settings
        .values
        .get_mut(TUNNEL)
        .and_then(Value::as_object_mut)
    {
        tunnel.remove(AUTH_KEY);
    }
    settings
}

/// settings.jsonc made whole: `values` over the defaults, with a word on each.
fn template(values: &Map<String, Value>) -> String {
    let get = |key: &str, default: Value| {
        let value = values.get(key).cloned().unwrap_or(default);
        serde_json::to_string_pretty(&value)
            .unwrap_or_default()
            .replace('\n', "\n  ")
    };
    let onboarded = values.get("onboarded").map_or_else(String::new, |v| {
        format!("  // 初期設定が完了しているか\n  \"onboarded\": {v},\n")
    });
    format!(
        "// Pinohub の設定。保存すると、すぐに反映されます。\n\
         // tailnet の認証キーは、このファイルには書きません。\n\
         {{\n\
         \x20 \"schemaVersion\": {SCHEMA_VERSION},\n\
         \x20 // 3pino Works Server のアドレス。例: http://100.x.y.z:8100\n\
         \x20 \"server_url\": {server},\n\
         \x20 // ベータ版も最新のバージョンにする\n\
         \x20 \"beta\": {beta},\n\
         {onboarded}\
         \x20 // tailnet での名前と、コントロールサーバー。空は既定\n\
         \x20 \"tunnel\": {tunnel},\n\
         \x20 // 拡張画面の画質。scale は 100・75・50、hz は 120・60\n\
         \x20 \"display\": {display}\n\
         }}\n",
        server = get(SERVER, json!("")),
        beta = get("beta", json!(false)),
        tunnel = get(TUNNEL, json!({ "hostname": "", "controlUrl": "" })),
        display = get("display", json!({ "scale": 100 })),
    )
}

/// Makes settings.jsonc when it is not there; whether it did.
fn make_settings(app: &AppPaths, values: &Map<String, Value>) -> std::io::Result<bool> {
    let made = app_paths::fs::atomic_write_if_unchanged(
        &app.settings_jsonc(),
        None,
        template(values).as_bytes(),
    )?;
    Ok(made == WriteIfUnchanged::Written)
}

/// Changes one key of settings.jsonc; the rest of the file stays as it is. The caller holds the lock.
fn update_setting(app: &AppPaths, key: &str, value: Value) -> Result<(), String> {
    let path = app.settings_jsonc();
    let failed = |e: std::io::Error| format!("設定ファイルを保存できません（{e}）");
    if matches!(read_file(&path), File::Missing) {
        // Removed while pinohub runs: made again whole, with the last values
        let mut values = settings(app).values;
        values.insert(key.into(), value.clone());
        if make_settings(app, &values).map_err(failed)? {
            return Ok(());
        }
    }
    jsonc::update_file(&path, key, &value)
        .map(|_| ())
        .map_err(|e| match e {
            JsoncError::Io(e) => failed(e),
            _ => UNREADABLE.into(),
        })
}

/// Keeps the values as read, for when the file cannot be read. The caller holds the lock.
fn remember(app: &AppPaths) {
    if !matches!(read_file(&app.settings_jsonc()), File::Values(_)) {
        return;
    }
    let mut values = settings(app).values;
    values.retain(|key, _| SETTING_KEYS.contains(&key.as_str()));
    let mut state = state(app);
    let values = Value::Object(values);
    if state.get(LAST) != Some(&values) {
        state.insert(LAST.into(), values);
        write_state(app, &state);
    }
}

/// An address the way the screen saves it (one that is none stays as it is).
fn tidy(url: &str) -> String {
    normalize_server(url).unwrap_or_else(|| url.to_owned())
}

/// The server's address as it is used.
fn address(values: &Map<String, Value>) -> String {
    tidy(values.get(SERVER).and_then(Value::as_str).unwrap_or(""))
}

/// Writes a changed server address into the old config.json too: the older apps read it there. A failure is tried
/// again at the next start (what was last written is kept). The caller holds the lock.
fn mirror_server(roots: &Roots, app: &AppPaths) {
    // Only what the file says now: settings that cannot be read do not take the old address away
    let File::Values(values) = read_file(&app.settings_jsonc()) else {
        return;
    };
    if values.get(SERVER).is_some_and(|v| !valid(SERVER, v)) {
        return;
    }
    let current = address(&values);
    let written = value_digest(Some(&json!(current)));
    if seen(app, SERVER).as_deref() == Some(written.as_str()) {
        return;
    }
    let done = read_object(&old_config(roots)).and_then(|old| {
        let there = old.as_ref().and_then(|m| m.get(SERVER)?.as_str());
        // (No file, and no address: none is made)
        if there.unwrap_or("") == current {
            Ok(())
        } else {
            write_old(roots, |map| {
                map.insert(SERVER.into(), json!(current));
            })
        }
    });
    match done {
        Ok(()) => set_seen(app, SERVER, written),
        Err(e) => crate::diag::warn(
            "data",
            &format!("the server's address is not in the old config.json ({e})"),
        ),
    }
}

/// What an older version changed in its config.json since the last start is taken over. The caller holds the lock.
fn take_over(roots: &Roots, app: &AppPaths) {
    // An old file that is not there, or cannot be read, says nothing
    let Ok(Some(old)) = read_object(&old_config(roots)) else {
        return;
    };
    for key in TAKEN_OVER {
        let theirs = old.get(key);
        let now = value_digest(theirs);
        match seen(app, key) {
            Some(before) if before == now => continue,
            // What was there before is not known: nothing is taken for changed
            None => {}
            Some(_) => {
                if let Some(theirs) = theirs {
                    let theirs = match theirs.as_str() {
                        Some(url) if key == SERVER => json!(tidy(url)),
                        _ => theirs.clone(),
                    };
                    if let Err(e) = take(app, key, theirs) {
                        crate::diag::warn(
                            "data",
                            &format!("{key} of the old config.json is not taken over ({e})"),
                        );
                        continue;
                    }
                }
            }
        }
        set_seen(app, key, now);
    }
    take_over_tunnel(app, &old);
}

/// One of the tunnel's choices in the old config.json; empty when it is not set, `None` when it is not a text.
fn choice<'a>(old: Option<&'a Map<String, Value>>, name: &str) -> Option<&'a str> {
    match old.and_then(|m| m.get(TUNNEL)?.get(name)) {
        None => Some(""),
        Some(value) => value.as_str(),
    }
}

/// The key of a tunnel's choice among the digests.
fn choice_key(name: &str) -> String {
    format!("{TUNNEL}.{name}")
}

/// The tunnel's choices that an older version changed. The others, the auth key among them, stay as they are now.
fn take_over_tunnel(app: &AppPaths, old: &Map<String, Value>) {
    let mut changed = Map::new();
    let mut compared = Vec::new();
    for name in TUNNEL_CHOICES {
        let Some(theirs) = choice(Some(old), name) else {
            continue;
        };
        let key = choice_key(name);
        let now = value_digest(Some(&json!(theirs)));
        match seen(app, &key) {
            Some(before) if before == now => continue,
            // (A file without the section was not written by a save of it: nothing is taken)
            Some(_) if old.contains_key(TUNNEL) => {
                changed.insert(name.into(), json!(theirs));
            }
            _ => {}
        }
        compared.push((key, now));
    }
    if !changed.is_empty() {
        // A save of the section without the auth key removes it
        changed
            .entry(AUTH_KEY)
            .or_insert_with(|| json!(auth_key(app)));
        if let Err(e) = take(app, TUNNEL, Value::Object(changed)) {
            crate::diag::warn(
                "data",
                &format!("the tunnel's choices of the old config.json are not taken over ({e})"),
            );
            return;
        }
    }
    for (key, now) in compared {
        set_seen(app, &key, now);
    }
}

/// Saves a value of the old config.json in its new place. One of another shape is left out.
fn take(app: &AppPaths, key: &str, value: Value) -> Result<(), String> {
    let fits = match key {
        "autostart" => value.is_boolean(),
        "started_version" => value.is_string(),
        _ => valid(key, &value),
    };
    if !fits {
        return Ok(());
    }
    match key {
        "autostart" | "started_version" => {
            let mut map = device(app)?;
            map.insert(key.into(), value);
            write_object(&app.device_json(), &map)
        }
        _ => save_section(app, key, value),
    }
}

/// At the start, with the unified folder: makes the settings when there are none, takes over what an older version
/// changed meanwhile, and keeps the values as read.
pub(super) fn at_start(layout: &Layout) {
    let Some(app) = layout.unified() else {
        return;
    };
    let _guard = lock();
    if matches!(read_file(&app.settings_jsonc()), File::Missing) {
        if let Err(e) = make_settings(app, &settings(app).values) {
            crate::diag::warn("data", &format!("cannot make settings.jsonc ({e})"));
        }
    }
    take_over(&layout.roots, app);
    remember(app);
    mirror_server(&layout.roots, app);
}

/// After a change of settings.jsonc: keeps the values and writes the server's address into the old file.
/// Returns what is wrong with the file.
pub(super) fn settings_changed_in(layout: &Layout) -> Option<String> {
    let app = layout.unified()?;
    {
        let _guard = lock();
        remember(app);
        mirror_server(&layout.roots, app);
    }
    settings_problem_in(layout)
}

/// What the screen is told about settings.jsonc.
pub(crate) fn settings_problem_in(layout: &Layout) -> Option<String> {
    let problem = settings(layout.unified()?).problem?;
    crate::diag::warn("data", &format!("settings.jsonc: {problem}"));
    Some(UNREADABLE.into())
}

// ---------------------------------------------------------------------------------------------- the auth key

pub(super) fn auth_path(app: &AppPaths) -> PathBuf {
    app.secrets_dir().join(AUTH_FILE)
}

fn auth_file(key: &str) -> Vec<u8> {
    json_bytes(&Map::from_iter([(AUTH_KEY.to_owned(), json!(key))]))
}

fn auth_key(app: &AppPaths) -> String {
    match read_object(&auth_path(app)) {
        Ok(map) => map
            .and_then(|m| m.get(AUTH_KEY)?.as_str().map(str::to_owned))
            .unwrap_or_default(),
        Err(e) => {
            crate::diag::warn("data", &e);
            String::new()
        }
    }
}

/// The caller holds the lock.
fn write_auth_key(app: &AppPaths, key: &str) -> Result<(), String> {
    // (A file that cannot be read reads as no key: saving no key leaves it)
    if auth_key(app) == key {
        return Ok(());
    }
    let path = auth_path(app);
    let written = if key.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        app_paths::fs::atomic_write_secret(&path, &auth_file(key))
    };
    written.map_err(|e| format!("認証キーを保存できません（{e}）"))?;
    // A key that a move set aside is not needed any more
    if let Ok(entries) = std::fs::read_dir(app.secrets_dir()) {
        let aside = format!("{AUTH_FILE}.before-migration-");
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&aside) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------- from the old file

pub(super) fn auth_from_old(old: &Map<String, Value>) -> Option<Vec<u8>> {
    let key = old.get(TUNNEL)?.get(AUTH_KEY)?.as_str()?;
    (!key.is_empty()).then(|| auth_file(key))
}

pub(super) fn device_from_old(old: &Map<String, Value>) -> Option<Vec<u8>> {
    let kept: Map<String, Value> = old
        .iter()
        .filter(|(key, value)| match key.as_str() {
            "device_id" => value.as_str().is_some_and(|id| !id.is_empty()),
            "started_version" => value.is_string(),
            "autostart" => value.is_boolean(),
            _ => false,
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    (!kept.is_empty()).then(|| json_bytes(&kept))
}

/// `local/state.json` as it starts: what the old folder holds now, so that a later change is one of an older version.
/// `tailnet`: the digest of the old node's state file.
pub(super) fn state_from_old(old: Option<&Map<String, Value>>, tailnet: String) -> Vec<u8> {
    let of = |key: &str| old.and_then(|m| m.get(key));
    let mut legacy: Map<String, Value> = TAKEN_OVER
        .iter()
        .map(|key| ((*key).to_owned(), json!(value_digest(of(key)))))
        .collect();
    for name in TUNNEL_CHOICES {
        let value = choice(old, name).unwrap_or("");
        legacy.insert(choice_key(name), json!(value_digest(Some(&json!(value)))));
    }
    legacy.insert(TAILNET.into(), json!(tailnet));
    let mut state = Map::from_iter([(LEGACY.to_owned(), Value::Object(legacy))]);
    if let Some(notice) = of(NOTICE).filter(|v| v.is_string()) {
        state.insert(NOTICE.into(), notice.clone());
    }
    json_bytes(&state)
}

/// settings.jsonc of the old config.json. Only the known values: nothing else may hold a secret there.
pub(super) fn settings_from_old(old: &Map<String, Value>) -> Vec<u8> {
    let server = tidy(old.get(SERVER).and_then(Value::as_str).unwrap_or(""));
    let mut values = Map::new();
    values.insert(SERVER.into(), json!(server));
    if let Some(beta) = old.get("beta").and_then(Value::as_bool) {
        values.insert("beta".into(), json!(beta));
    }
    // A setup from before the flag is over when a server was set
    let onboarded = old.get("onboarded").and_then(Value::as_bool);
    if let Some(onboarded) = onboarded.or((!server.is_empty()).then_some(true)) {
        values.insert("onboarded".into(), json!(onboarded));
    }
    let text = |key: &str| {
        let value = old.get(TUNNEL).and_then(|t| t.get(key));
        value.and_then(Value::as_str).unwrap_or("")
    };
    values.insert(
        TUNNEL.into(),
        json!({ "hostname": text("hostname"), "controlUrl": text("controlUrl") }),
    );
    let number = |key: &str, default: u64| {
        let value = old.get("display").and_then(|d| d.get(key));
        value.and_then(Value::as_u64).unwrap_or(default)
    };
    let mut display = json!({ "scale": number("scale", 100) });
    // A rate that was set: `display::Options` reads what it says
    let fps = old.get("display").and_then(|d| d.get("fps"));
    if let Some(fps) = fps.and_then(Value::as_u64) {
        display["fps"] = json!(fps);
    }
    values.insert("display".into(), display);
    template(&values).into_bytes()
}

// ---------------------------------------------------------------------------------------------- the values

/// The settings, from whichever folder is in use.
fn values(layout: &Layout) -> Map<String, Value> {
    match layout.unified() {
        Some(app) => settings(app).values,
        None => old_values(&layout.roots),
    }
}

/// Pre-releases count as the latest.
pub(crate) fn beta_in(layout: &Layout) -> bool {
    values(layout)
        .get("beta")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub(crate) fn set_beta_in(layout: &Layout, value: bool) -> Result<(), String> {
    set_section_in(layout, "beta", json!(value))
}

/// 3pino Works Server (`http://host:8100`); empty: none. The apps read the same key.
pub(crate) fn server_url_in(layout: &Layout) -> String {
    let values = values(layout);
    match layout.unified() {
        Some(_) => address(&values),
        None => values
            .get(SERVER)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    }
}

pub(crate) fn set_server_url_in(layout: &Layout, url: &str) -> Result<(), String> {
    let _guard = lock();
    let Some(app) = layout.unified() else {
        write_old(&layout.roots, |map| {
            map.insert(SERVER.into(), json!(url));
        })?;
        // A move that stopped half way can leave unified settings, which the other apps read first
        if let Some(root) = &layout.roots.unified {
            let path = root.join("settings.jsonc");
            if path.is_file() {
                if let Err(e) = jsonc::update_file(&path, SERVER, &json!(url)) {
                    crate::diag::warn(
                        "data",
                        &format!("{} is not updated ({e})", path.display()),
                    );
                }
            }
        }
        return Ok(());
    };
    update_setting(app, SERVER, json!(url))?;
    remember(app);
    mirror_server(&layout.roots, app);
    Ok(())
}

/// Whether the first-run setup is over: it was finished, or the server was set already (a version before it).
pub(crate) fn onboarded_in(layout: &Layout) -> bool {
    values(layout)
        .get("onboarded")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| !server_url_in(layout).is_empty())
}

pub(crate) fn set_onboarded_in(layout: &Layout, value: bool) -> Result<(), String> {
    set_section_in(layout, "onboarded", json!(value))
}

/// A key of the settings as it is (the tunnel's and the display's choices). The tunnel's has the auth key in it,
/// wherever that is kept.
pub(crate) fn section_in(layout: &Layout, key: &str) -> Option<Value> {
    let found = values(layout).remove(key);
    match layout.unified() {
        Some(app) if key == TUNNEL => {
            let mut tunnel = match found {
                Some(Value::Object(map)) => map,
                _ => Map::new(),
            };
            tunnel.insert(AUTH_KEY.into(), json!(auth_key(app)));
            Some(Value::Object(tunnel))
        }
        _ => found,
    }
}

pub(crate) fn set_section_in(layout: &Layout, key: &str, value: Value) -> Result<(), String> {
    let _guard = lock();
    let Some(app) = layout.unified() else {
        return write_old(&layout.roots, |map| {
            map.insert(key.into(), value);
        });
    };
    save_section(app, key, value)?;
    remember(app);
    Ok(())
}

/// The caller holds the lock.
fn save_section(app: &AppPaths, key: &str, value: Value) -> Result<(), String> {
    let value = match value {
        Value::Object(mut chosen) if key == TUNNEL => {
            // Not while the rest cannot be saved
            if matches!(read_file(&app.settings_jsonc()), File::Broken(_)) {
                return Err(UNREADABLE.into());
            }
            let auth = chosen.remove(AUTH_KEY);
            write_auth_key(app, auth.as_ref().and_then(Value::as_str).unwrap_or(""))?;
            // Keys the screen does not know stay
            let mut tunnel = match settings(app).values.remove(TUNNEL) {
                Some(Value::Object(map)) => map,
                _ => Map::new(),
            };
            tunnel.extend(chosen);
            Value::Object(tunnel)
        }
        value => value,
    };
    update_setting(app, key, value)
}

/// What the last notification about the administrator rights was for.
#[cfg(any(windows, test))]
pub(crate) fn notice_in(layout: &Layout) -> Option<String> {
    let found = match layout.unified() {
        Some(app) => state(app).remove(NOTICE),
        None => old_values(&layout.roots).remove(NOTICE),
    };
    found?.as_str().map(str::to_owned)
}

#[cfg(any(windows, test))]
pub(crate) fn set_notice_in(layout: &Layout, what: &str) -> Result<(), String> {
    set_state_in(layout, NOTICE, json!(what))
}

/// A key of `local/state.json` (of the old config.json while there is no unified folder).
#[cfg(any(windows, target_os = "linux", test))]
fn set_state_in(layout: &Layout, key: &str, value: Value) -> Result<(), String> {
    let _guard = lock();
    match layout.unified() {
        Some(app) => {
            let mut state = state(app);
            state.insert(key.into(), value);
            write_object(&app.state_json(), &state)
        }
        None => write_old(&layout.roots, |map| {
            map.insert(key.into(), value);
        }),
    }
}

/// What installs left to the user before Pinohub started again for its own update, as the versions before kept it.
#[cfg(test)]
pub(crate) fn set_install_notices_in(layout: &Layout, notices: Value) -> Result<(), String> {
    set_state_in(layout, INSTALL_NOTICES, notices)
}

/// What an older version kept, removed: it is shown once.
pub(crate) fn take_install_notices_in(layout: &Layout) -> Option<Value> {
    take_state_in(layout, INSTALL_NOTICES)
}

/// Keeps how installs ended (objects with an `id`) for the screen that could not be told; a later result of an app
/// replaces the earlier one.
pub(crate) fn add_install_results_in(layout: &Layout, results: Vec<Value>) -> Result<(), String> {
    let mut kept = match take_state_in(layout, INSTALL_RESULTS) {
        Some(Value::Object(kept)) => kept,
        _ => Map::new(),
    };
    for result in results {
        if let Some(id) = result.get("id").and_then(Value::as_str) {
            kept.insert(id.to_owned(), result.clone());
        }
    }
    set_state_in(layout, INSTALL_RESULTS, Value::Object(kept))
}

/// What [`add_install_results_in`] kept, removed: it is shown once.
pub(crate) fn take_install_results_in(layout: &Layout) -> Vec<Value> {
    match take_state_in(layout, INSTALL_RESULTS) {
        Some(Value::Object(kept)) => kept.into_iter().map(|(_, result)| result).collect(),
        _ => Vec::new(),
    }
}

/// The state's value of `key`, removed.
fn take_state_in(layout: &Layout, key: &str) -> Option<Value> {
    let _guard = lock();
    let Some(app) = layout.unified() else {
        if !old_values(&layout.roots).contains_key(key) {
            return None;
        }
        let mut found = None;
        if let Err(e) = write_old(&layout.roots, |map| found = map.remove(key)) {
            crate::diag::warn("data", &e);
        }
        return found;
    };
    let mut state = state(app);
    let found = state.remove(key)?;
    write_state(app, &state);
    Some(found)
}

/// `device_id`, `started_version`, `autostart`.
fn device_value(layout: &Layout, key: &str) -> Option<Value> {
    match layout.unified() {
        Some(app) => device(app).ok()?.remove(key),
        None => old_values(&layout.roots).remove(key),
    }
}

fn set_device_value(layout: &Layout, key: &str, value: Value) -> Result<(), String> {
    let _guard = lock();
    match layout.unified() {
        Some(app) => {
            let mut map = device(app)?;
            map.insert(key.into(), value);
            write_object(&app.device_json(), &map)
        }
        None => write_old(&layout.roots, |map| {
            map.insert(key.into(), value);
        }),
    }
}

/// This PC's ID for the server (made once: 32 characters of `A-Za-z0-9_-`, like Android's).
pub(crate) fn device_id_in(
    layout: &Layout,
    make: impl FnOnce() -> String,
) -> Result<String, String> {
    let known = |value: Option<Value>| match value {
        Some(Value::String(id)) if !id.is_empty() => Some(id),
        _ => None,
    };
    if let Some(id) = known(device_value(layout, "device_id")) {
        return Ok(id);
    }
    // Lost in the unified folder: the old folder's, so that the server sees the same device
    let id = known(old_values(&layout.roots).remove("device_id")).unwrap_or_else(make);
    set_device_value(layout, "device_id", json!(id))?;
    Ok(id)
}

/// Records that this version has started, and says whether the last start was another version (or none was known
/// yet): the first start after an update (or after the first install of a version that records this).
pub(crate) fn first_start_of_version_in(layout: &Layout, current: &str) -> bool {
    if !started_other_version_in(layout, current) {
        return false;
    }
    if let Err(e) = set_device_value(layout, "started_version", json!(current)) {
        crate::diag::warn("data", &e);
    }
    true
}

/// Whether the last start was another version (or none was known). Does not record anything: that is
/// [`first_start_of_version_in`], later in the start.
pub(crate) fn started_other_version_in(layout: &Layout, current: &str) -> bool {
    device_value(layout, "started_version")
        .as_ref()
        .and_then(Value::as_str)
        != Some(current)
}

/// Whether the user turned the start at login on (kept here too: an update can lose the OS's entry, see `autostart.rs`).
pub(crate) fn autostart_wanted_in(layout: &Layout) -> bool {
    device_value(layout, "autostart")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

pub(crate) fn set_autostart_wanted_in(layout: &Layout, value: bool) -> Result<(), String> {
    set_device_value(layout, "autostart", json!(value))
}

/// This PC's name on the tailnet, as it was last said.
pub(crate) fn tailnet_name_in(layout: &Layout) -> Option<String> {
    match device_value(layout, "tailnet_name") {
        Some(Value::String(name)) if !name.is_empty() => Some(name),
        _ => None,
    }
}

pub(crate) fn set_tailnet_name_in(layout: &Layout, name: &str) -> Result<(), String> {
    set_device_value(layout, "tailnet_name", json!(name))
}

// ---------------------------------------------------------------------------------------------- for this run

fn current() -> Result<Layout, String> {
    super::layout().ok_or_else(|| NO_FOLDER.into())
}

pub fn beta() -> bool {
    current().is_ok_and(|l| beta_in(&l))
}

pub fn set_beta(value: bool) -> Result<(), String> {
    set_beta_in(&current()?, value)
}

pub fn autostart_wanted() -> bool {
    current().is_ok_and(|l| autostart_wanted_in(&l))
}

pub fn set_autostart_wanted(value: bool) -> Result<(), String> {
    set_autostart_wanted_in(&current()?, value)
}

pub fn started_other_version(version: &str) -> bool {
    current().is_ok_and(|l| started_other_version_in(&l, version))
}

/// See [`first_start_of_version_in`]. `false` when there is no config folder.
pub fn first_start_of_version(version: &str) -> bool {
    current().is_ok_and(|l| first_start_of_version_in(&l, version))
}

pub fn onboarded() -> bool {
    current().is_ok_and(|l| onboarded_in(&l))
}

pub fn set_onboarded(value: bool) -> Result<(), String> {
    set_onboarded_in(&current()?, value)
}

pub fn server_url() -> String {
    current().map(|l| server_url_in(&l)).unwrap_or_default()
}

pub fn set_server_url(url: &str) -> Result<(), String> {
    set_server_url_in(&current()?, url)
}

pub fn section(key: &str) -> Option<Value> {
    section_in(&current().ok()?, key)
}

pub fn set_section(key: &str, value: Value) -> Result<(), String> {
    set_section_in(&current()?, key, value)
}

#[cfg(any(windows, test))]
pub fn notice() -> Option<String> {
    notice_in(&current().ok()?)
}

#[cfg(any(windows, test))]
pub fn set_notice(what: &str) -> Result<(), String> {
    set_notice_in(&current()?, what)
}

pub fn add_install_results(results: Vec<Value>) -> Result<(), String> {
    add_install_results_in(&current()?, results)
}

pub fn take_install_results() -> Vec<Value> {
    current()
        .map(|layout| take_install_results_in(&layout))
        .unwrap_or_default()
}

pub fn take_install_notices() -> Option<Value> {
    take_install_notices_in(&current().ok()?)
}

pub fn device_id(make: impl FnOnce() -> String) -> Result<String, String> {
    device_id_in(&current()?, make)
}

pub fn tailnet_name() -> Option<String> {
    tailnet_name_in(&current().ok()?)
}

pub fn set_tailnet_name(name: &str) -> Result<(), String> {
    set_tailnet_name_in(&current()?, name)
}
