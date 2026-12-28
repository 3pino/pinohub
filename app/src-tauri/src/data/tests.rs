use super::{migrate, store, take_window_state, Layout, Roots};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri_kit::app_paths::{self, AppPaths};

const KEY: &str = "tskey-auth-SECRET";

/// A PC in a temporary folder, removed with it.
struct Pc {
    dir: PathBuf,
}

impl Pc {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pinohub-data-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn roots(&self) -> Roots {
        Roots {
            unified: Some(self.dir.join("works").join("pinohub")),
            config: self.dir.join("config"),
            cache: self.dir.join("cache"),
            local_data: self.dir.join("local-data"),
        }
    }

    fn app(&self) -> AppPaths {
        AppPaths::from_root(self.roots().unified.unwrap()).unwrap()
    }

    /// The start of pinohub.
    fn start(&self) -> Layout {
        migrate::run(self.roots())
    }

    fn old(&self, file: &str) -> PathBuf {
        self.dir.join("config").join(file)
    }

    fn old_config(&self) -> Value {
        json_of(&self.old("config.json"))
    }

    /// What the version before this one left.
    fn set_up_old(&self) {
        write(
            &self.old("config.json"),
            &json!({
                "schema_version": 1,
                "server_url": "http://s:8100",
                "beta": true,
                "device_id": "device-1",
                "autostart": true,
                "started_version": "0.3.16",
                "tunnel": { "hostname": "my-pc", "authKey": KEY, "controlUrl": "https://hs.example" },
                "tunnelNotice": "approved-once",
                "display": { "scale": 75, "fps": 30 },
                "unknown": "kept",
            })
            .to_string(),
        );
        for (file, body) in [
            ("tunnel/config.json", "the old core's config"),
            ("tunnel/core.log", "old log"),
            ("tunnel/tailscale/tailscaled.state", "node-1"),
            ("tunnel/tailscale/tailscaled.log1.txt", "a log"),
            ("tunnel/tailscale/profile-data/abc/netmap-cache", "a netmap"),
        ] {
            write(&self.old(file), body);
        }
    }

    /// Every file under `dir`, with its content.
    fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_owned()];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    folders.push(entry.path());
                } else {
                    found.push((entry.path(), std::fs::read(entry.path()).unwrap()));
                }
            }
        }
        found.sort();
        found
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn json_of(path: &Path) -> Value {
    app_paths::jsonc::parse_value(&std::fs::read(path).unwrap()).unwrap()
}

fn settings_of(pc: &Pc) -> Value {
    json_of(&pc.app().settings_jsonc())
}

/// Replaces `from` with `to` in a file, as an editor does.
fn edit(path: &Path, from: &str, to: &str) {
    let before = text(path);
    assert!(before.contains(from), "{from} is not in {before}");
    std::fs::write(path, before.replace(from, to)).unwrap();
}

#[test]
fn a_new_install_starts_in_the_unified_folder_and_makes_no_old_one() {
    let pc = Pc::new("new");
    let layout = pc.start();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    let settings = settings_of(&pc);
    assert_eq!(settings["schemaVersion"], 1);
    assert_eq!(settings["server_url"], "");
    assert_eq!(settings["beta"], false);
    assert_eq!(
        settings["tunnel"],
        json!({ "hostname": "", "controlUrl": "" })
    );
    assert_eq!(settings["display"], json!({ "scale": 100 }));
    assert!(!store::onboarded_in(&layout));
    assert_eq!(
        store::device_id_in(&layout, || "made".into()).unwrap(),
        "made"
    );
    assert!(!pc.old("config.json").exists());

    // Setup: the server, then the flag. The older apps read the address in the old file.
    store::set_onboarded_in(&layout, false).unwrap();
    store::set_server_url_in(&layout, "http://s:8100").unwrap();
    assert!(!store::onboarded_in(&layout));
    store::set_onboarded_in(&layout, true).unwrap();
    assert!(store::onboarded_in(&layout));
    assert_eq!(
        pc.old_config(),
        json!({ "schema_version": 1, "server_url": "http://s:8100" })
    );
    // The next start changes nothing
    let before = Pc::files(&pc.dir);
    pc.start();
    assert_eq!(Pc::files(&pc.dir), before);
}

/// What a start does first (`data::move_into_app`): all but the settings goes into `app/`, and is read there
#[test]
fn the_moved_data_is_read_in_app() {
    let pc = Pc::new("into-app");
    pc.set_up_old();
    pc.start();
    let app = pc.app();
    let device = json_of(&app.device_json());
    let auth = text(&store::auth_path(&app));

    let done = app_paths::layout::move_into_app(&app, &[], || Ok(())).unwrap();
    assert!(done.left.is_empty(), "{:?}", done.left);
    let layout = pc.start();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    assert_eq!(layout.sync_dir(), app.app_dir().join("local").join("sync"));
    assert_eq!(app.secrets_dir(), app.app_dir().join("secrets"));
    assert_eq!(json_of(&app.device_json()), device);
    assert_eq!(text(&store::auth_path(&app)), auth);
    let node = app.secrets_dir().join(store::TAILSCALE_STATE).join("tailscaled.state");
    assert_eq!(text(&node), "node-1");
    let mut top: Vec<String> = std::fs::read_dir(app.root())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    top.sort();
    assert_eq!(top, ["app", "settings.jsonc"]);
}

#[test]
fn what_an_install_left_is_shown_once_after_the_restart() {
    // In the unified folder, and in the old one when the move failed
    for failed_move in [false, true] {
        let pc = Pc::new(if failed_move { "left-old" } else { "left" });
        if failed_move {
            pc.set_up_old();
            std::fs::create_dir_all(pc.app().device_json()).unwrap();
        }
        let layout = pc.start();
        assert_eq!(
            layout.unified().is_none(),
            failed_move,
            "{}",
            layout.describe()
        );
        assert_eq!(store::take_install_notices_in(&layout), None);
        let left = json!({ "kakiume": "restartFcitx5" });
        store::set_install_notices_in(&layout, left.clone()).unwrap();
        // The results, a later one of an app in place of its earlier one
        assert!(store::take_install_results_in(&layout).is_empty());
        let first = vec![
            json!({ "id": "fixplor", "ok": false }),
            json!({ "id": "pinohub", "ok": true }),
        ];
        store::add_install_results_in(&layout, first).unwrap();
        let later = vec![json!({ "id": "fixplor", "ok": true })];
        store::add_install_results_in(&layout, later).unwrap();
        // The new start
        let layout = pc.start();
        assert_eq!(store::take_install_notices_in(&layout), Some(left));
        assert_eq!(store::take_install_notices_in(&layout), None);
        assert_eq!(
            store::take_install_results_in(&layout),
            [
                json!({ "id": "fixplor", "ok": true }),
                json!({ "id": "pinohub", "ok": true }),
            ]
        );
        assert!(store::take_install_results_in(&layout).is_empty());
    }
}

#[test]
fn the_old_data_is_split_into_the_unified_folder() {
    let pc = Pc::new("move");
    pc.set_up_old();
    let old = Pc::files(&pc.dir.join("config"));
    let layout = pc.start();
    let app = pc.app();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    assert_eq!(Pc::files(&pc.dir.join("config")), old, "the old data stays");

    let settings = settings_of(&pc);
    assert_eq!(settings["server_url"], "http://s:8100");
    assert_eq!(settings["beta"], true);
    // A version before the flag: a set server is a finished setup
    assert_eq!(settings["onboarded"], true);
    assert_eq!(
        settings["tunnel"],
        json!({ "hostname": "my-pc", "controlUrl": "https://hs.example" })
    );
    assert_eq!(settings["display"], json!({ "scale": 75, "fps": 30 }));
    assert!(settings.get("unknown").is_none());

    assert_eq!(store::server_url_in(&layout), "http://s:8100");
    assert!(store::beta_in(&layout));
    assert!(store::onboarded_in(&layout));
    assert!(store::autostart_wanted_in(&layout));
    assert!(store::started_other_version_in(&layout, "0.3.17"));
    assert!(!store::started_other_version_in(&layout, "0.3.16"));
    assert_eq!(
        store::device_id_in(&layout, || "new".into()).unwrap(),
        "device-1"
    );
    assert_eq!(store::notice_in(&layout).as_deref(), Some("approved-once"));
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap(),
        json!({ "hostname": "my-pc", "controlUrl": "https://hs.example", "authKey": KEY })
    );

    let state = app.secrets_dir().join("tailscale-state");
    assert_eq!(text(&state.join("tailscaled.state")), "node-1");
    assert_eq!(
        text(&state.join("profile-data/abc/netmap-cache")),
        "a netmap"
    );
    assert!(!state.join("tailscaled.log1.txt").exists());
    // The core's config and logs are made again
    assert!(!app.secrets_dir().join("core.json").exists());

    // The auth key is among the secrets and nowhere else
    for (path, body) in Pc::files(app.root()) {
        let has_key = body.windows(KEY.len()).any(|w| w == KEY.as_bytes());
        assert_eq!(
            has_key,
            path == app.secrets_dir().join("tunnel-auth.json"),
            "{}",
            path.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&app.secrets_dir()), 0o700);
        assert_eq!(mode(&state), 0o700);
        for (path, _) in Pc::files(&app.secrets_dir()) {
            assert_eq!(mode(&path), 0o600, "{}", path.display());
        }
    }

    // A second start changes nothing
    let before = Pc::files(&pc.dir);
    pc.start();
    assert_eq!(Pc::files(&pc.dir), before);
}

#[test]
fn a_move_that_stops_leaves_the_old_folders_in_use_and_is_tried_again() {
    let pc = Pc::new("stopped");
    pc.set_up_old();
    // A folder where a file is to be placed
    let in_the_way = pc.app().device_json();
    std::fs::create_dir_all(&in_the_way).unwrap();

    let layout = pc.start();
    assert!(layout.unified().is_none(), "{}", layout.describe());
    assert!(
        !pc.app().settings_jsonc().exists(),
        "no file is made instead"
    );
    assert!(!pc.app().secrets_dir().join("tunnel-auth.json").exists());
    // As before: the same values, read and written in the old file, other keys kept
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
    assert_eq!(
        store::device_id_in(&layout, || "new".into()).unwrap(),
        "device-1"
    );
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["authKey"],
        KEY
    );
    store::set_server_url_in(&layout, "http://other:8100").unwrap();
    assert_eq!(pc.old_config()["server_url"], "http://other:8100");
    assert_eq!(pc.old_config()["unknown"], "kept");

    std::fs::remove_dir(&in_the_way).unwrap();
    let layout = pc.start();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    assert_eq!(store::server_url_in(&layout), "http://other:8100");
    assert_eq!(
        store::device_id_in(&layout, || "new".into()).unwrap(),
        "device-1"
    );
}

#[test]
fn a_broken_old_file_is_not_moved_or_written_over_and_an_empty_one_is_nothing() {
    let pc = Pc::new("broken-old");
    write(&pc.old("config.json"), "{\"server_url\": ");
    let layout = pc.start();
    assert!(layout.unified().is_none());
    assert!(!pc.app().settings_jsonc().exists());
    assert!(store::set_server_url_in(&layout, "http://s:8100").is_err());
    assert!(store::set_beta_in(&layout, true).is_err());
    assert_eq!(text(&pc.old("config.json")), "{\"server_url\": ");

    write(&pc.old("config.json"), "");
    let layout = pc.start();
    assert!(layout.unified().is_some(), "{}", layout.describe());
}

#[test]
fn what_the_user_writes_in_the_file_stays_and_a_broken_one_is_left_alone() {
    let pc = Pc::new("by-hand");
    pc.set_up_old();
    let layout = pc.start();
    let file = pc.app().settings_jsonc();

    edit(&file, "  \"beta\": true", "  // mine\n  \"beta\": false");
    edit(&file, "http://s:8100\"", "http://other:8100/\"");
    let typed = text(&file);
    assert_eq!(store::settings_changed_in(&layout), None);
    assert_eq!(text(&file), typed, "what the user typed is not rewritten");
    assert_eq!(store::server_url_in(&layout), "http://other:8100");
    assert_eq!(pc.old_config()["server_url"], "http://other:8100");
    // The older apps' file keeps the rest
    assert_eq!(pc.old_config()["beta"], true);
    assert!(!store::beta_in(&layout));
    store::set_beta_in(&layout, true).unwrap();
    assert!(text(&file).contains("// mine"));

    // An address the other apps could not read: the last one stays in use
    edit(&file, "http://other:8100/", "typo:8100");
    assert!(store::settings_changed_in(&layout).is_some());
    assert_eq!(store::server_url_in(&layout), "http://other:8100");
    assert_eq!(pc.old_config()["server_url"], "http://other:8100");
    edit(&file, "typo:8100", "http://other:8100");

    // A value a key cannot have: the last one stays in use, the rest applies
    edit(&file, "https://hs.example", "hs.example");
    edit(&file, "\"my-pc\"", "\"renamed\"");
    assert!(store::settings_changed_in(&layout).is_some());
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["controlUrl"],
        "https://hs.example"
    );
    edit(&file, "\"hs.example\"", "\"https://hs.example\"");
    assert_eq!(store::settings_changed_in(&layout), None);

    // A file that cannot be read: the values last read, and it is not written over
    let broken = "{ \"server_url\": ";
    std::fs::write(&file, broken).unwrap();
    assert!(store::settings_changed_in(&layout).is_some());
    assert_eq!(store::server_url_in(&layout), "http://other:8100");
    assert!(store::beta_in(&layout));
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["hostname"],
        "renamed"
    );
    assert!(store::set_beta_in(&layout, false).is_err());
    assert!(store::set_server_url_in(&layout, "http://x:8100").is_err());
    let tunnel = json!({ "hostname": "x", "authKey": "another", "controlUrl": "" });
    assert!(store::set_section_in(&layout, "tunnel", tunnel).is_err());
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["authKey"],
        KEY,
        "nothing of a refused save is kept"
    );
    assert_eq!(text(&file), broken);
    assert_eq!(pc.old_config()["server_url"], "http://other:8100");
    // The next start too
    let layout = pc.start();
    assert_eq!(store::server_url_in(&layout), "http://other:8100");
    assert_eq!(text(&file), broken);
}

#[test]
fn saving_the_tunnel_keeps_the_key_out_of_the_settings_and_the_old_file() {
    let pc = Pc::new("key");
    pc.set_up_old();
    let layout = pc.start();
    let save = |key: &str| {
        let tunnel = json!({ "hostname": "pc", "authKey": key, "controlUrl": "" });
        store::set_section_in(&layout, "tunnel", tunnel).unwrap();
    };
    save("tskey-new");
    assert!(!text(&pc.app().settings_jsonc()).contains("tskey"));
    assert!(!text(&pc.app().state_json()).contains("tskey"));
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["authKey"],
        "tskey-new"
    );
    // The older apps need no key: the old file stays as it was
    assert_eq!(pc.old_config()["tunnel"]["authKey"], KEY);
    save("");
    assert!(!pc.app().secrets_dir().join("tunnel-auth.json").exists());
    assert_eq!(store::section_in(&layout, "tunnel").unwrap()["authKey"], "");
    // And it does not come back at the next start
    let layout = pc.start();
    assert_eq!(store::section_in(&layout, "tunnel").unwrap()["authKey"], "");
}

#[test]
fn what_an_older_version_changed_is_taken_over_and_the_rest_stays() {
    let pc = Pc::new("rollback");
    pc.set_up_old();
    let layout = pc.start();
    // Changed in the new version
    let tunnel = json!({ "hostname": "new-name", "authKey": KEY, "controlUrl": "" });
    store::set_section_in(&layout, "tunnel", tunnel).unwrap();
    write(
        &pc.app()
            .secrets_dir()
            .join("tailscale-state/tailscaled.state"),
        "node-1, as the new version left it",
    );
    // The older version again: it saves what it changes, and its own version
    let mut old = pc.old_config();
    old["server_url"] = json!("http://changed:8100");
    old["beta"] = json!(false);
    old["autostart"] = json!(false);
    old["started_version"] = json!("0.3.16");
    old["display"] = json!({ "scale": 50, "fps": 60 });
    write(&pc.old("config.json"), &old.to_string());

    let layout = pc.start();
    assert_eq!(store::server_url_in(&layout), "http://changed:8100");
    assert!(!store::beta_in(&layout));
    assert!(!store::autostart_wanted_in(&layout));
    assert_eq!(
        store::section_in(&layout, "display").unwrap(),
        json!({ "scale": 50, "fps": 60 })
    );
    // Not changed there: the new version's stay
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["hostname"],
        "new-name"
    );
    let state = pc
        .app()
        .secrets_dir()
        .join("tailscale-state/tailscaled.state");
    assert_eq!(text(&state), "node-1, as the new version left it");

    // Signed in again under the older version, with another name
    write(&pc.old("tunnel/tailscale/tailscaled.state"), "node-2");
    let mut old = pc.old_config();
    old["tunnel"] = json!({ "hostname": "older", "authKey": "tskey-older", "controlUrl": "" });
    write(&pc.old("config.json"), &old.to_string());
    let layout = pc.start();
    assert_eq!(text(&state), "node-2");
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap(),
        json!({ "hostname": "older", "authKey": "tskey-older", "controlUrl": "" })
    );
    assert!(!text(&pc.app().settings_jsonc()).contains("tskey"));
}

#[test]
fn a_change_of_one_tunnel_choice_in_an_older_version_brings_back_no_other() {
    let pc = Pc::new("one-choice");
    pc.set_up_old();
    let layout = pc.start();
    let saved = |layout: &Layout| store::section_in(layout, "tunnel").unwrap();
    // Changed in the new version: the key and the control server
    let new =
        json!({ "hostname": "my-pc", "authKey": "tskey-new", "controlUrl": "https://new.example" });
    store::set_section_in(&layout, "tunnel", new).unwrap();
    // The older version changes the name only (it saves the whole section, with the values it has)
    let change = |name: &str, value: &str| {
        let mut old = pc.old_config();
        old["tunnel"][name] = json!(value);
        write(&pc.old("config.json"), &old.to_string());
        pc.start()
    };
    let layout = change("hostname", "older-name");
    assert_eq!(
        saved(&layout),
        json!({ "hostname": "older-name", "authKey": "tskey-new", "controlUrl": "https://new.example" })
    );
    // Then the control server only
    let layout = change("controlUrl", "https://older.example");
    assert_eq!(
        saved(&layout),
        json!({ "hostname": "older-name", "authKey": "tskey-new", "controlUrl": "https://older.example" })
    );
    // A key that is removed there is removed
    let layout = change("authKey", "");
    assert_eq!(saved(&layout)["authKey"], "");
    assert_eq!(saved(&layout)["hostname"], "older-name");
    assert!(!pc.app().secrets_dir().join("tunnel-auth.json").exists());
}

/// config.json as v0.3.15 wrote it (the keys in order, no notice, `tun` among the tunnel's choices) and its folder.
fn set_up_v0_3_15(pc: &Pc) {
    let config = r#"{
  "autostart": true,
  "beta": false,
  "device_id": "kZ3qP0s8mXcV1bN5aD7fG2hJ4lQ6wE9r",
  "display": {
    "fps": 30,
    "scale": 75
  },
  "onboarded": true,
  "schema_version": 1,
  "server_url": "http://100.64.0.10:8100",
  "started_version": "0.3.15",
  "tunnel": {
    "authKey": "",
    "controlUrl": "",
    "hostname": "",
    "tun": true
  }
}"#;
    write(&pc.old("config.json"), config);
    for (file, body) in [
        ("tunnel/config.json", "the old core's config"),
        ("tunnel/core.log", "old log"),
        ("tunnel/core.prev.log", "old log"),
        ("tunnel/core.stderr.log", ""),
        // (Of a process that is gone)
        ("tunnel/core.pid", "999999999"),
        ("tunnel/tailscale/tailscaled.state", "node-1"),
        ("tunnel/tailscale/tailscaled.log.conf", "the log's id"),
        ("tunnel/tailscale/tailscaled.log1.txt", "a log"),
        ("tunnel/tailscale/tailscaled.log2.txt", "a log"),
    ] {
        write(&pc.old(file), body);
    }
}

#[test]
fn the_data_of_v0_3_15_moves_and_its_return_changes_only_what_it_changed() {
    let pc = Pc::new("v0315");
    set_up_v0_3_15(&pc);
    let layout = pc.start();
    let app = pc.app();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    assert_eq!(store::server_url_in(&layout), "http://100.64.0.10:8100");
    assert!(!store::beta_in(&layout));
    assert!(store::onboarded_in(&layout));
    assert!(store::autostart_wanted_in(&layout));
    assert!(store::started_other_version_in(&layout, "0.3.17"));
    assert_eq!(
        store::device_id_in(&layout, || "new".into()).unwrap(),
        "kZ3qP0s8mXcV1bN5aD7fG2hJ4lQ6wE9r"
    );
    assert_eq!(
        settings_of(&pc)["tunnel"],
        json!({ "hostname": "", "controlUrl": "" })
    );
    assert_eq!(
        settings_of(&pc)["display"],
        json!({ "scale": 75, "fps": 30 })
    );
    assert!(!app.secrets_dir().join("tunnel-auth.json").exists());
    let state = app.secrets_dir().join("tailscale-state");
    assert_eq!(text(&state.join("tailscaled.state")), "node-1");
    assert_eq!(text(&state.join("tailscaled.log.conf")), "the log's id");
    assert!(!state.join("tailscaled.log2.txt").exists());

    // In the new version: an auth key and a control server
    let new = json!({ "hostname": "", "authKey": KEY, "controlUrl": "https://hs.example" });
    store::set_section_in(&layout, "tunnel", new).unwrap();
    // v0.3.15 again: the name is changed on its screen, which saves the whole section as it has it
    let mut old = pc.old_config();
    old["tunnel"] = json!({ "authKey": "", "controlUrl": "", "hostname": "desk", "tun": true });
    write(&pc.old("config.json"), &old.to_string());
    let layout = pc.start();
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap(),
        json!({ "hostname": "desk", "authKey": KEY, "controlUrl": "https://hs.example" })
    );
    // And the key is changed there
    old["tunnel"]["authKey"] = json!("tskey-older");
    write(&pc.old("config.json"), &old.to_string());
    let layout = pc.start();
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap(),
        json!({ "hostname": "desk", "authKey": "tskey-older", "controlUrl": "https://hs.example" })
    );
    for (path, body) in Pc::files(app.root()) {
        let has_key = body.windows(5).any(|w| w == b"tskey");
        assert!(
            !has_key || path.starts_with(app.secrets_dir()),
            "{}",
            path.display()
        );
    }
}

/// Placing stops in the middle: the old folders stay in use, and the next start places what is there by then.
#[cfg(target_os = "linux")]
#[test]
fn a_move_that_stops_while_the_files_are_placed_is_made_again() {
    let pc = Pc::new("half");
    pc.set_up_old();
    // A file that is there already, with a name too long to be set aside under: placing fails at it
    let name = "n".repeat(240);
    write(
        &pc.old(&format!("tunnel/tailscale/profile-data/{name}")),
        "the old one",
    );
    let app = pc.app();
    let state = app.secrets_dir().join("tailscale-state");
    let in_the_way = state.join("profile-data").join(&name);
    write(&in_the_way, "another");

    let layout = pc.start();
    assert!(layout.unified().is_none(), "{}", layout.describe());
    // Some are placed already; the settings, placed last, are not
    assert!(app.secrets_dir().join("tunnel-auth.json").exists());
    assert!(state.join("profile-data/abc/netmap-cache").exists());
    assert!(!state.join("tailscaled.state").exists());
    assert!(!app.settings_jsonc().exists());
    assert!(!app.local_dir().join("migration-state.json").exists());
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
    // Meanwhile, in the old folders
    write(
        &pc.old("tunnel/tailscale/tailscaled.state"),
        "node-1, later",
    );
    let tunnel = json!({ "hostname": "my-pc", "authKey": "tskey-later", "controlUrl": "" });
    store::set_section_in(&layout, "tunnel", tunnel).unwrap();

    std::fs::remove_file(&in_the_way).unwrap();
    let layout = pc.start();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    // What was placed before the stop is replaced with what the old folders hold now
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["authKey"],
        "tskey-later"
    );
    assert_eq!(text(&state.join("tailscaled.state")), "node-1, later");
    assert_eq!(text(&in_the_way), "the old one");
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
}

#[test]
fn a_new_version_the_older_one_recorded_is_told_again() {
    let pc = Pc::new("versions");
    pc.set_up_old();
    let layout = pc.start();
    assert!(store::first_start_of_version_in(&layout, "0.3.17"));
    assert!(!store::first_start_of_version_in(&layout, "0.3.17"));
    // Back to an older one (another than at the move), then this one again
    let mut old = pc.old_config();
    old["started_version"] = json!("0.3.15");
    write(&pc.old("config.json"), &old.to_string());
    let layout = pc.start();
    assert!(store::started_other_version_in(&layout, "0.3.17"));
    assert!(store::autostart_wanted_in(&layout));
}

#[test]
fn the_server_changed_in_the_new_version_is_not_taken_back() {
    let pc = Pc::new("mirror");
    pc.set_up_old();
    let layout = pc.start();
    store::set_server_url_in(&layout, "http://new:8100").unwrap();
    assert_eq!(pc.old_config()["server_url"], "http://new:8100");
    let layout = pc.start();
    assert_eq!(store::server_url_in(&layout), "http://new:8100");
    // Edited while pinohub was not running
    edit(&pc.app().settings_jsonc(), "new:8100", "edited:8100");
    let layout = pc.start();
    assert_eq!(store::server_url_in(&layout), "http://edited:8100");
    assert_eq!(pc.old_config()["server_url"], "http://edited:8100");
    assert_eq!(pc.old_config()["unknown"], "kept");
}

#[test]
fn two_starts_at_once_move_the_data_once() {
    let pc = Pc::new("twice");
    pc.set_up_old();
    let layouts: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..2).map(|_| scope.spawn(|| pc.start())).collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    for layout in layouts {
        assert!(layout.unified().is_some(), "{}", layout.describe());
        assert_eq!(store::server_url_in(&layout), "http://s:8100");
        assert_eq!(
            store::section_in(&layout, "tunnel").unwrap()["authKey"],
            KEY
        );
    }
    let kept: Vec<_> = Pc::files(pc.app().root())
        .into_iter()
        .filter(|(path, _)| path.to_string_lossy().contains("before-migration"))
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
}

#[test]
fn parallel_saves_do_not_lose_settings() {
    let pc = Pc::new("parallel");
    let layout = pc.start();
    std::thread::scope(|scope| {
        let layout = &layout;
        scope.spawn(|| store::set_beta_in(layout, true).unwrap());
        scope.spawn(|| store::set_onboarded_in(layout, true).unwrap());
        scope.spawn(|| store::set_server_url_in(layout, "http://s:8100").unwrap());
        scope.spawn(|| store::set_autostart_wanted_in(layout, true).unwrap());
    });
    assert!(store::beta_in(&layout));
    assert!(store::onboarded_in(&layout));
    assert!(store::autostart_wanted_in(&layout));
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
}

#[test]
fn the_files_that_are_made_again_go_to_their_new_folders() {
    let pc = Pc::new("folders");
    let layout = pc.start();
    let root = pc.app().root().to_owned();
    assert_eq!(layout.downloads_dir(), root.join("cache/downloads"));
    assert_eq!(layout.display_tools_dir(), root.join("tools/display"));
    assert_eq!(layout.display_log(), root.join("logs/display.log"));
    assert_eq!(
        layout.display_measure_log(),
        root.join("logs/display-measure.log")
    );
    assert_eq!(
        layout.display_last_error(),
        root.join("logs/display-last-error.txt")
    );
    // In the old folders, as before
    let old = Layout::in_old(pc.roots(), "test");
    assert_eq!(old.downloads_dir(), pc.dir.join("cache/downloads"));
    assert_eq!(
        old.display_log(),
        pc.dir.join("local-data/display/display.log")
    );
}

#[test]
fn the_diagnostic_log_has_a_folder_with_the_old_folders_in_use_too() {
    let pc = Pc::new("diag-logs");
    let layout = pc.start();
    let unified = pc.app().logs_dir();
    assert_eq!(layout.diag_logs_dir(), unified);
    // The move did not work, the unified folder can still be written
    assert_eq!(Layout::in_old(pc.roots(), "test").diag_logs_dir(), unified);
    // It cannot: a file is where the folder should be
    let mut roots = pc.roots();
    write(&pc.dir.join("blocked"), "a file");
    roots.unified = Some(pc.dir.join("blocked"));
    assert_eq!(
        Layout::in_old(roots, "test").diag_logs_dir(),
        pc.dir.join("config/logs")
    );
}

#[test]
fn the_window_s_place_is_taken_over_once() {
    let pc = Pc::new("window");
    let new = pc.app().window_state_json();
    let old = pc.dir.join("identifier/.window-state.json");
    // Neither: the new one
    assert_eq!(
        take_window_state(&new, &old).unwrap(),
        new.to_str().unwrap()
    );
    write(&old, "old place");
    assert_eq!(
        take_window_state(&new, &old).unwrap(),
        new.to_str().unwrap()
    );
    assert_eq!(text(&new), "old place");
    write(&new, "new place");
    take_window_state(&new, &old).unwrap();
    assert_eq!(text(&new), "new place");
    assert_eq!(text(&old), "old place");
}

#[cfg(target_os = "linux")]
#[test]
fn a_core_left_running_ends_before_its_state_is_copied() {
    let pc = Pc::new("left-core");
    pc.set_up_old();
    // A shell under the core's name
    let core = pc.dir.join("pinohub-core");
    std::os::unix::fs::symlink("/bin/sh", &core).unwrap();
    let mut child = std::process::Command::new(&core)
        .args(["-c", "while :; do sleep 0.1; done"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    write(&pc.old("tunnel/core.pid"), &child.id().to_string());

    let layout = pc.start();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    let ended = child.try_wait().unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert!(ended.is_some(), "the core still runs");
}
