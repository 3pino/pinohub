use super::{cleanup, migrate, store, take_window_state, Layout, Roots};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use tauri_kit::app_paths::{self, AppPaths};

const KEY: &str = "tskey-auth-SECRET";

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

    fn start(&self) -> Layout {
        migrate::run(self.roots()).0
    }

    /// A start of the app, which also removes the old places.
    fn launch(&self) -> Layout {
        self.launch_with(self.roots(), &|_| None)
    }

    fn launch_with(&self, roots: Roots, env: &dyn Fn(&str) -> Option<OsString>) -> Layout {
        let window = self.dir.join("identifier");
        super::start(roots, |layout, earlier| {
            cleanup::remove(layout, earlier, &window, &self.dir, env);
        })
    }

    /// What a version before the move left, with the node signed in to the tailnet.
    fn set_up_everything(&self) {
        self.set_up_old();
        write(
            &self.old("tunnel/tailscale/tailscaled.state"),
            &signed_in("one"),
        );
        for file in [
            "config/config.json.tmp",
            "config/tunnel/core.prev.log",
            "config/tunnel/core.stderr.log",
            "config/logs/app.log",
            "cache/downloads/disnans/app.AppImage",
            "local-data/display/adb/adb.exe",
            "local-data/display/ffmpeg/bin/ffmpeg.exe",
            "local-data/display/adb.zip",
            "local-data/display/display.log",
            "local-data/display/last-error.txt",
            "identifier/.window-state.json",
        ] {
            write(&self.dir.join(file), "old");
        }
        std::fs::create_dir_all(self.old("tunnel/Taildrop")).unwrap();
    }

    fn old(&self, file: &str) -> PathBuf {
        self.dir.join("config").join(file)
    }

    fn old_config(&self) -> Value {
        json_of(&self.old("config.json"))
    }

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

    store::set_onboarded_in(&layout, false).unwrap();
    store::set_server_url_in(&layout, "http://s:8100").unwrap();
    assert!(!store::onboarded_in(&layout));
    store::set_onboarded_in(&layout, true).unwrap();
    assert!(store::onboarded_in(&layout));
    assert!(!pc.old("config.json").exists());
    let before = Pc::files(&pc.dir);
    pc.start();
    assert_eq!(Pc::files(&pc.dir), before);
}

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
        assert!(store::take_install_results_in(&layout).is_empty());
        let first = vec![
            json!({ "id": "fixplor", "ok": false }),
            json!({ "id": "pinohub", "ok": true }),
        ];
        store::add_install_results_in(&layout, first).unwrap();
        let later = vec![json!({ "id": "fixplor", "ok": true })];
        store::add_install_results_in(&layout, later).unwrap();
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
    assert_eq!(settings["onboarded"], true);
    assert_eq!(
        settings["tunnel"],
        json!({ "hostname": "my-pc", "controlUrl": "https://hs.example" })
    );
    assert_eq!(settings["display"], json!({ "scale": 75 }));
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
    assert!(!app.secrets_dir().join("core.json").exists());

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

    let before = Pc::files(&pc.dir);
    pc.start();
    assert_eq!(Pc::files(&pc.dir), before);
}

#[test]
fn a_move_that_stops_leaves_the_old_folders_in_use_and_is_tried_again() {
    let pc = Pc::new("stopped");
    pc.set_up_old();
    let in_the_way = pc.app().device_json();
    std::fs::create_dir_all(&in_the_way).unwrap();

    let layout = pc.start();
    assert!(layout.unified().is_none(), "{}", layout.describe());
    assert!(
        !pc.app().settings_jsonc().exists(),
        "no file is made instead"
    );
    assert!(!pc.app().secrets_dir().join("tunnel-auth.json").exists());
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
    assert!(!store::beta_in(&layout));
    store::set_beta_in(&layout, true).unwrap();
    assert!(text(&file).contains("// mine"));

    edit(&file, "http://other:8100/", "typo:8100");
    assert!(store::settings_changed_in(&layout).is_some());
    assert_eq!(store::server_url_in(&layout), "http://other:8100");
    edit(&file, "typo:8100", "http://other:8100");

    edit(&file, "https://hs.example", "hs.example");
    edit(&file, "\"my-pc\"", "\"renamed\"");
    assert!(store::settings_changed_in(&layout).is_some());
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["controlUrl"],
        "https://hs.example"
    );
    edit(&file, "\"hs.example\"", "\"https://hs.example\"");
    assert_eq!(store::settings_changed_in(&layout), None);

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
    assert_eq!(
        pc.old_config()["server_url"],
        "http://s:8100",
        "the old file stays as it was"
    );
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
    assert_eq!(pc.old_config()["tunnel"]["authKey"], KEY);
    save("");
    assert!(!pc.app().secrets_dir().join("tunnel-auth.json").exists());
    assert_eq!(store::section_in(&layout, "tunnel").unwrap()["authKey"], "");
    let layout = pc.start();
    assert_eq!(store::section_in(&layout, "tunnel").unwrap()["authKey"], "");
}

#[test]
fn only_the_login_of_an_older_version_is_taken_over() {
    let pc = Pc::new("rollback");
    pc.set_up_old();
    pc.start();
    let state = pc
        .app()
        .secrets_dir()
        .join("tailscale-state/tailscaled.state");
    write(&state, "node-1, as the new version left it");
    // The older version runs again
    let mut old = pc.old_config();
    old["server_url"] = json!("http://changed:8100");
    write(&pc.old("config.json"), &old.to_string());
    let layout = pc.start();
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
    assert_eq!(text(&state), "node-1, as the new version left it");
    // Signed in again under the older version
    write(
        &pc.old("tunnel/tailscale/tailscaled.state"),
        &signed_in("two"),
    );
    pc.start();
    assert_eq!(text(&state), signed_in("two"));
}

#[test]
fn an_older_version_which_is_not_signed_in_takes_nothing_over() {
    let pc = Pc::new("not-signed-in");
    pc.set_up_old();
    std::fs::remove_dir_all(pc.old("tunnel/tailscale")).unwrap();
    pc.start();
    let state = pc
        .app()
        .secrets_dir()
        .join("tailscale-state/tailscaled.state");
    write(&state, &signed_in("new"));
    // The older version runs, and no one signs in there
    write(
        &pc.old("tunnel/tailscale/tailscaled.state"),
        r#"{"_machinekey":"k"}"#,
    );
    pc.start();
    assert_eq!(text(&state), signed_in("new"));
}

/// config.json as v0.3.15 wrote it.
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
fn the_data_of_v0_3_15_moves() {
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
    assert_eq!(settings_of(&pc)["display"], json!({ "scale": 75 }));
    assert!(!app.secrets_dir().join("tunnel-auth.json").exists());
    let state = app.secrets_dir().join("tailscale-state");
    assert_eq!(text(&state.join("tailscaled.state")), "node-1");
    assert_eq!(text(&state.join("tailscaled.log.conf")), "the log's id");
    assert!(!state.join("tailscaled.log2.txt").exists());
}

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
    assert!(app.secrets_dir().join("tunnel-auth.json").exists());
    assert!(state.join("profile-data/abc/netmap-cache").exists());
    assert!(!state.join("tailscaled.state").exists());
    assert!(!app.settings_jsonc().exists());
    assert!(!app.local_dir().join("migration-state.json").exists());
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
    write(
        &pc.old("tunnel/tailscale/tailscaled.state"),
        "node-1, later",
    );
    let tunnel = json!({ "hostname": "my-pc", "authKey": "tskey-later", "controlUrl": "" });
    store::set_section_in(&layout, "tunnel", tunnel).unwrap();

    std::fs::remove_file(&in_the_way).unwrap();
    let layout = pc.start();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["authKey"],
        "tskey-later"
    );
    assert_eq!(text(&state.join("tailscaled.state")), "node-1, later");
    assert_eq!(text(&in_the_way), "the old one");
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
}

#[test]
fn a_new_version_is_told_once() {
    let pc = Pc::new("versions");
    pc.set_up_old();
    let layout = pc.start();
    assert!(store::first_start_of_version_in(&layout, "0.3.17"));
    assert!(!store::first_start_of_version_in(&layout, "0.3.17"));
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
    assert_eq!(Layout::in_old(pc.roots(), "test").diag_logs_dir(), unified);
    // A file where the folder should be: it cannot be written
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

/// A node state as Tailscale writes it once signed in.
fn signed_in(login: &str) -> String {
    json!({ "_machinekey": "m", "profile-1a2b": login }).to_string()
}

/// The files in the old places.
fn left(pc: &Pc) -> Vec<String> {
    let mut found: Vec<String> = ["config", "cache", "local-data", "identifier"]
        .iter()
        .flat_map(|folder| Pc::files(&pc.dir.join(folder)))
        .map(|(path, _)| {
            let path = path.strip_prefix(&pc.dir).unwrap();
            path.to_string_lossy().replace('\\', "/")
        })
        .collect();
    found.sort();
    found
}

#[test]
fn the_old_places_are_removed_by_the_start_after_the_move() {
    let pc = Pc::new("removed");
    pc.set_up_everything();
    let before = left(&pc);
    let layout = pc.launch();
    assert!(layout.unified().is_some(), "{}", layout.describe());
    assert_eq!(left(&pc), before);

    let layout = pc.launch();
    assert_eq!(left(&pc), Vec::<String>::new());
    for folder in ["config", "cache", "local-data"] {
        assert!(!pc.dir.join(folder).exists(), "{folder}");
    }
    // The window-state plugin makes it again at every end of the app: removing it would be done, and logged,
    // at every start
    assert!(pc.dir.join("identifier").is_dir());
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
    assert_eq!(
        store::section_in(&layout, "tunnel").unwrap()["authKey"],
        KEY
    );
    assert_eq!(
        store::device_id_in(&layout, || "new".into()).unwrap(),
        "device-1"
    );
    let state = pc
        .app()
        .secrets_dir()
        .join("tailscale-state/tailscaled.state");
    assert_eq!(text(&state), signed_in("one"));
}

#[test]
fn what_the_new_files_do_not_hold_stays() {
    let pc = Pc::new("not-held");
    pc.set_up_everything();
    pc.start();
    // The key was cleared and the node signed out since
    std::fs::remove_file(pc.app().secrets_dir().join("tunnel-auth.json")).unwrap();
    let state = pc
        .app()
        .secrets_dir()
        .join("tailscale-state/tailscaled.state");
    write(&state, r#"{"_machinekey":"m","profile-1a2b":null}"#);
    pc.launch();
    assert_eq!(
        left(&pc),
        [
            "config/config.json",
            "config/config.json.tmp",
            "config/tunnel/config.json",
            "config/tunnel/tailscale/profile-data/abc/netmap-cache",
            "config/tunnel/tailscale/tailscaled.log1.txt",
            "config/tunnel/tailscale/tailscaled.state",
        ]
    );
}

/// The key is not needed once the node is signed in.
#[test]
fn a_cleared_key_goes_once_the_node_is_signed_in() {
    let pc = Pc::new("cleared-key");
    pc.set_up_everything();
    pc.launch();
    std::fs::remove_file(pc.app().secrets_dir().join("tunnel-auth.json")).unwrap();
    pc.launch();
    assert_eq!(left(&pc), Vec::<String>::new());
}

#[test]
fn the_old_key_stays_while_the_new_file_of_it_is_broken() {
    let pc = Pc::new("broken-key");
    pc.set_up_everything();
    pc.launch();
    write(&pc.app().secrets_dir().join("tunnel-auth.json"), "{ broken");
    pc.launch();
    assert!(pc.old("config.json").exists());
    assert!(pc.old("tunnel/config.json").exists());
}

/// A new file which is a link to the old one: removing the old one would end both.
#[cfg(unix)]
#[test]
fn an_old_file_which_a_new_one_is_a_link_to_stays() {
    let pc = Pc::new("linked-new");
    pc.set_up_everything();
    pc.launch();
    let links = [
        (
            pc.app()
                .secrets_dir()
                .join("tailscale-state/tailscaled.state"),
            pc.old("tunnel/tailscale/tailscaled.state"),
        ),
        (pc.app().device_json(), pc.old("config.json")),
    ];
    for (new, old) in &links {
        std::fs::remove_file(new).unwrap();
        std::os::unix::fs::symlink(old, new).unwrap();
    }
    pc.launch();
    for (new, old) in &links {
        assert!(old.is_file(), "{}", old.display());
        assert!(new.is_file(), "{}", new.display());
    }
}

#[test]
fn the_old_settings_stay_while_a_file_is_broken() {
    for broken in ["settings", "device", "old"] {
        let pc = Pc::new(&format!("broken-{broken}"));
        pc.set_up_everything();
        pc.start();
        let file = match broken {
            "settings" => pc.app().settings_jsonc(),
            "device" => pc.app().device_json(),
            _ => pc.old("config.json"),
        };
        write(&file, "{ broken");
        pc.launch();
        assert!(pc.old("config.json").exists(), "{broken}");
    }
}

#[test]
fn nothing_is_removed_while_a_variable_replaces_a_folder() {
    let pc = Pc::new("replaced");
    pc.set_up_everything();
    pc.launch();
    let before = left(&pc);
    for name in ["THREEPINO_WORKS_HOME", "PINOHUB_CONFIG_DIR"] {
        pc.launch_with(pc.roots(), &|asked| {
            (asked == name).then(|| "/elsewhere".into())
        });
        assert_eq!(left(&pc), before, "{name}");
    }
}

#[test]
fn nothing_is_removed_while_an_older_version_s_sign_in_is_not_taken_over() {
    let pc = Pc::new("not-taken");
    pc.set_up_everything();
    pc.launch();
    // Signed in again under the older version, and the state in use cannot be written
    write(
        &pc.old("tunnel/tailscale/tailscaled.state"),
        &signed_in("two"),
    );
    let state = pc
        .app()
        .secrets_dir()
        .join("tailscale-state/tailscaled.state");
    std::fs::remove_file(&state).unwrap();
    std::fs::create_dir(&state).unwrap();
    let before = left(&pc);
    pc.launch();
    assert_eq!(left(&pc), before);

    std::fs::remove_dir(&state).unwrap();
    pc.launch();
    assert_eq!(text(&state), signed_in("two"));
    assert_eq!(left(&pc), Vec::<String>::new());
}

#[test]
fn nothing_is_taken_over_once_the_old_places_are_retired() {
    let pc = Pc::new("retired");
    pc.set_up_everything();
    pc.launch();
    pc.launch();
    // A version before runs again, starts anew there and signs in
    write(
        &pc.old("config.json"),
        r#"{"server_url":"","device_id":"another"}"#,
    );
    write(
        &pc.old("tunnel/tailscale/tailscaled.state"),
        &signed_in("two"),
    );
    let layout = pc.launch();
    let state = pc
        .app()
        .secrets_dir()
        .join("tailscale-state/tailscaled.state");
    assert_eq!(text(&state), signed_in("one"));
    assert_eq!(store::server_url_in(&layout), "http://s:8100");
    // What it left is removed again
    assert_eq!(left(&pc), Vec::<String>::new());
}

#[test]
fn what_is_not_the_app_s_stays_in_the_old_places() {
    let pc = Pc::new("kept");
    pc.set_up_old();
    write(
        &pc.old("tunnel/tailscale/tailscaled.state"),
        &signed_in("one"),
    );
    // On Windows the cache and the local data are one folder, and the app is installed there
    let mut roots = pc.roots();
    roots.local_data = roots.cache.clone();
    write(&pc.dir.join("cache/display/adb/adb.exe"), "old");
    write(&pc.dir.join("cache/downloads/app.apk"), "old");
    let kept = [
        "cache/pinohub.exe",
        "config/link.sock",
        "config/sync/folders.json",
        "config/tunnel/Taildrop/photo.jpg",
    ];
    for file in kept {
        write(&pc.dir.join(file), "kept");
    }
    pc.launch_with(roots.clone(), &|_| None);
    pc.launch_with(roots, &|_| None);
    assert_eq!(left(&pc), kept);
}

#[cfg(unix)]
#[test]
fn nothing_is_removed_through_a_linked_old_folder() {
    let pc = Pc::new("linked");
    pc.set_up_everything();
    let dotfiles = pc.dir.join("dotfiles");
    std::fs::rename(pc.dir.join("config"), &dotfiles).unwrap();
    std::os::unix::fs::symlink(&dotfiles, pc.dir.join("config")).unwrap();
    pc.launch();
    let before = Pc::files(&dotfiles);
    pc.launch();
    assert_eq!(Pc::files(&dotfiles), before);
}
