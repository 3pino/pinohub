//! Pinohub Sync on Android (development/sync.md, 「Android の Pinohub」): `host` runs in a process of its own
//! (`dev.pinohub.app:sync`), so that what Android does to it (it ends a process which holds a file of a card that is
//! taken out) leaves the VPN and the connection to the server alone. Kotlin (`plugins/hub`, `sync/`) loads this
//! library there, calls in through JNI (`SyncNative`) and is asked for what only Android knows: the route to the
//! server (from the core's process), the permission, the network, the storages and the notifications. The screen
//! reaches it through the core's provider.

use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use jni::objects::{GlobalRef, JObject, JString, JValue};
use jni::sys::jstring;
use jni::{JNIEnv, JavaVM};
use pinohub_sync_core::protocol::api::{Choice, RevertMode};
use pinohub_sync_core::protocol::{path as names, ConflictPolicy};
use pinohub_sync_core::{Gate, Hold, JoinChoice, Triggers};
use reqwest::blocking::Client;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri_kit::app_paths;

use super::host::{self, Chosen, Options, PhoneApps, SideRef, SyncHost};
use super::news::Told;
use super::remote::{lock, Clients, Server};
use super::Picked;

/// Local changes are synchronised once they have been still for a moment. There is no interval of its own: Android
/// wakes the app now and then, and tells of pushes, the screen and the network.
const TRIGGERS: Triggers = Triggers {
    interval: None,
    watch: Some(Duration::from_secs(3)),
};
/// What was told of the folders, so that it is not told again after the process starts anew.
const TOLD_FILE: &str = "told.json";

/// The Kotlin object which answers for the system (`SyncBridge`).
struct Bridge {
    vm: JavaVM,
    object: GlobalRef,
}

impl Bridge {
    fn ask<T>(
        &self,
        call: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>,
    ) -> Option<T> {
        // detached when the thread ends
        let mut env = self.vm.attach_current_thread_permanently().ok()?;
        let answer = env.with_local_frame(8, |env| call(env, self.object.as_obj()));
        if answer.is_err() {
            let _ = env.exception_clear();
        }
        answer.ok()
    }

    /// The apps of 「アプリの設定」 by the versions installed. Without an answer none is synchronised.
    fn apps(&self) -> PhoneApps {
        self.ask(|env, object| {
            let value = env
                .call_method(object, "apps", "()Ljava/lang/String;", &[])?
                .l()?;
            let value = JString::from(value);
            let text = env.get_string(&value)?;
            Ok(String::from(text))
        })
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
    }

    /// The server's address and the proxy to reach it through.
    fn route(&self) -> Route {
        self.ask(|env, object| {
            let value = env
                .call_method(object, "route", "()Ljava/lang/String;", &[])?
                .l()?;
            let value = JString::from(value);
            let text = env.get_string(&value)?;
            Ok(String::from(text))
        })
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
    }

    /// Without an answer the cycles wait.
    fn gate(&self) -> Option<Hold> {
        match self.ask(|env, object| env.call_method(object, "gate", "()I", &[])?.i()) {
            Some(0) => None,
            Some(1) => Some(Hold::NoAccess),
            _ => Some(Hold::Waiting),
        }
    }

    /// Without an answer the storage is taken as away.
    fn mounted(&self, path: &Path) -> bool {
        self.ask(|env, object| {
            let path = env.new_string(path.to_string_lossy())?;
            env.call_method(
                object,
                "mounted",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&path)],
            )?
            .z()
        })
        .unwrap_or(false)
    }

    fn changed(&self, folders: usize) {
        let folders = i32::try_from(folders).unwrap_or(i32::MAX);
        self.ask(|env, object| {
            env.call_method(object, "changed", "(I)V", &[JValue::Int(folders)])?
                .v()
        });
    }

    fn notify(&self, body: &str) {
        self.ask(|env, object| {
            let body = env.new_string(body)?;
            env.call_method(
                object,
                "tell",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&body)],
            )?
            .v()
        });
    }

    fn log(&self, warn: bool, line: &str) {
        self.ask(|env, object| {
            let line = env.new_string(line)?;
            env.call_method(
                object,
                "log",
                "(ZLjava/lang/String;)V",
                &[JValue::Bool(warn.into()), JValue::Object(&line)],
            )?
            .v()
        });
    }
}

#[derive(Default, Deserialize)]
struct Route {
    url: String,
    proxy: Option<String>,
}

struct AndroidServer {
    bridge: Arc<Bridge>,
    device_id: String,
    clients: Clients,
}

impl Server for AndroidServer {
    fn url(&self) -> String {
        self.bridge.route().url
    }

    fn client(&self) -> Result<Client, String> {
        self.clients.get(self.bridge.route().proxy)
    }

    fn device_id(&self) -> String {
        self.device_id.clone()
    }
}

/// What Kotlin knows of the device when the sync starts.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    /// `<files>/3pino-works/pinohub/local/sync`
    dir: PathBuf,
    device: String,
    tailnet_name: Option<String>,
    device_id: String,
    /// The shared storage, from which folders are named.
    home: PathBuf,
    /// Where a folder is downloaded to unless another place is picked.
    documents: PathBuf,
    /// Nothing in or around these is synchronised: the app's own folders, and each storage's `Android`.
    private: Vec<PathBuf>,
}

/// The sync of this process.
struct App {
    host: SyncHost,
    bridge: Arc<Bridge>,
    told: Mutex<Told>,
    told_file: PathBuf,
    picked: Picked,
    home: PathBuf,
    documents: PathBuf,
}

static BRIDGE: OnceLock<Arc<Bridge>> = OnceLock::new();
static APP: OnceLock<App> = OnceLock::new();

/// A line for the core's log.
pub(crate) fn log(warn: bool, scope: &str, message: &str) {
    if let Some(bridge) = BRIDGE.get() {
        bridge.log(warn, &format!("{scope}: {message}"));
    }
}

fn start(config: Config, bridge: Arc<Bridge>) {
    let gate = bridge.clone();
    let storages = bridge.clone();
    let apps = bridge.clone();
    let host = SyncHost::start(Options {
        dir: config.dir.clone(),
        server: Arc::new(AndroidServer {
            bridge: bridge.clone(),
            device_id: config.device_id,
            clients: Clients::default(),
        }),
        device: config.device,
        tailnet_name: config.tailnet_name,
        home: Some(config.home.clone()),
        private: config.private,
        triggers: TRIGGERS,
        quiet: Duration::from_secs(3),
        changed: Arc::new(|| {
            if let Some(app) = APP.get() {
                app.changed();
            }
        }),
        gate: Gate::new(move || gate.gate()),
        mounted: Some(Arc::new(move |path: &Path| storages.mounted(path))),
        after_sleep: false,
        system: Some(config.home.clone()),
        // where the apps keep the copy of their settings (tauri-kit's shared-settings)
        works: Some(config.home.join(".3pino-works")),
        phone_apps: Some(Arc::new(move || apps.apps())),
    });
    let told_file = config.dir.join(TOLD_FILE);
    let told = fs::read(&told_file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let app = APP.get_or_init(|| App {
        host,
        bridge,
        told: Mutex::new(told),
        told_file,
        picked: Picked::default(),
        home: config.home,
        documents: config.documents,
    });
    app.changed();
}

fn value(of: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(of).map_err(|e| e.to_string())
}

/// An argument under the name the screen gives it.
fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(args.get(name).cloned().unwrap_or_default())
        .map_err(|_| format!("bad argument: {name}"))
}

impl App {
    /// Something the view shows may have changed. Called from the engines' threads.
    fn changed(&self) {
        let mut told = lock(&self.told);
        let view = self.host.view();
        self.bridge.changed(view.folders.len());
        let before = told.clone();
        let mut news = told.news(&view);
        news.extend(
            self.host
                .take_removed()
                .into_iter()
                .map(|folder| format!("{folder}: 全デバイスで解除されました")),
        );
        if *told != before {
            let written = serde_json::to_vec(&*told)
                .map_err(std::io::Error::from)
                .and_then(|bytes| app_paths::fs::atomic_write(&self.told_file, &bytes));
            if let Err(e) = written {
                log(
                    true,
                    "sync",
                    &format!("cannot keep what was told: {}", e.kind()),
                );
            }
        }
        for body in news {
            self.bridge.notify(&body);
        }
    }

    /// The screen's commands (the names are the PC's, pc.rs), and what Kotlin asks by itself.
    fn call(&self, method: &str, args: &Value) -> Result<Value, String> {
        let host = &self.host;
        let id = || arg::<String>(args, "id");
        let maybe_id = || arg::<Option<String>>(args, "id");
        match method {
            // what the core knows of the device's name, on each wake (SyncEngine.kt)
            "sync_names" => {
                host.set_device_names(arg(args, "device")?, arg(args, "tailnetName")?);
                Ok(Value::Null)
            }
            "sync_status" => value(host.view()),
            "sync_server" => value(host.server()),
            "sync_share_entries" => value(host.share_entries(&arg::<String>(args, "path")?)?),
            "sync_default_folder" => {
                let name: String = arg(args, "name")?;
                if names::check_name(&name).is_err() {
                    return Ok(Value::Null);
                }
                let root = self.documents.join(name).display().to_string();
                value(self.picked.place(root, Some(&self.home)))
            }
            // what the system's folder picker returned
            "sync_picked" => value(self.picked.place(arg(args, "root")?, Some(&self.home))),
            "sync_check" => {
                let root: String = arg(args, "root")?;
                self.picked.check(&root)?;
                let chosen = Chosen {
                    all: arg(args, "all")?,
                    here: arg(args, "here")?,
                };
                value(host.check_with(&root, &arg::<String>(args, "path")?, &chosen)?)
            }
            "sync_add" => {
                let root: String = arg(args, "root")?;
                self.picked.check(&root)?;
                let chosen = Chosen {
                    all: arg(args, "all")?,
                    here: arg(args, "here")?,
                };
                let path: String = arg(args, "path")?;
                let choice: Option<JoinChoice> = arg(args, "choice")?;
                value(host.add_with(&root, &path, arg(args, "ifEmpty")?, choice, chosen)?)
            }
            "sync_excludes" => value(host.excludes(maybe_id()?.as_deref(), arg(args, "chosen")?)?),
            "sync_parted" => {
                let list: Vec<String> = arg(args, "list")?;
                let base: Vec<String> = arg(args, "base")?;
                value(host.parted(&list, &base)?)
            }
            "sync_excluded" => value(host.excluded(&id()?)?),
            "sync_set_excludes" => {
                let list: Vec<String> = arg(args, "list")?;
                let base: Vec<String> = arg(args, "base")?;
                value(host.set_excludes(&id()?, &list, &base)?)
            }
            "sync_turn" => value(host::turn(
                &arg::<Vec<String>>(args, "list")?,
                &arg::<String>(args, "condition")?,
                &arg::<String>(args, "path")?,
                arg(args, "dir")?,
                arg(args, "excluded")?,
            )?),
            "sync_check_list" => value(host::mistakes(&arg::<Vec<String>>(args, "list")?)),
            "sync_tree" => {
                let root: Option<String> = arg(args, "root")?;
                if let Some(root) = &root {
                    self.picked.check(root)?;
                }
                let list: Vec<String> = arg(args, "list")?;
                let open: Vec<String> = arg(args, "open")?;
                let selection: String = arg(args, "selection")?;
                value(host.tree(
                    maybe_id()?.as_deref(),
                    root.as_deref(),
                    &list,
                    &selection,
                    &open,
                    arg(args, "fresh")?,
                )?)
            }
            "sync_cancel_add" => {
                host.cancel_add();
                Ok(Value::Null)
            }
            "sync_root" => value(host.root_of(&id()?)?),
            "sync_now" => {
                host.sync_now(maybe_id()?.as_deref());
                Ok(Value::Null)
            }
            "sync_wait" => {
                host.sync_and_wait(maybe_id()?.as_deref());
                Ok(Value::Null)
            }
            "sync_set_paused" => value(host.set_paused(&id()?, arg(args, "paused")?)?),
            "sync_set_policy" => {
                let policy: ConflictPolicy = arg(args, "policy")?;
                value(host.set_policy(&id()?, policy)?)
            }
            "sync_approve" => value(host.approve(&id()?, &arg::<String>(args, "token")?)?),
            "sync_revert" => value(host.revert(&id()?, &arg::<String>(args, "token")?)?),
            "sync_app_settings_check" => value(host.check_app_settings()?),
            "sync_app_settings_start" => {
                let choice: Option<JoinChoice> = arg(args, "choice")?;
                value(host.start_app_settings(choice)?)
            }
            "sync_remove" => value(host.remove(&id()?).map(drop)?),
            "sync_remove_all" => value(host.remove_all(&id()?)?),
            "sync_revert_change" => {
                let mode: RevertMode = arg(args, "mode")?;
                value(host.revert_change(
                    &id()?,
                    &arg::<String>(args, "change")?,
                    mode,
                    arg(args, "path")?,
                    arg(args, "preview")?,
                )?)
            }
            "sync_problems" => value(host.problems(&id()?)?),
            "sync_conflicts" => value(host.conflicts(&id()?)?),
            "sync_conflict" => value(host.conflict(&id()?, &arg::<String>(args, "conflict")?)?),
            "sync_resolve" => {
                let choice: Choice = arg(args, "choice")?;
                value(host.resolve(
                    &id()?,
                    &arg::<String>(args, "conflict")?,
                    choice,
                    arg(args, "currentVersion")?,
                )?)
            }
            "sync_files" => value(host.listed_files(&id()?)?),
            "sync_changes" => {
                let before: Option<String> = arg(args, "before")?;
                value(host.changes(&id()?, before.as_deref())?)
            }
            "sync_change" => {
                let after: Option<String> = arg(args, "after")?;
                value(host.change(&id()?, &arg::<String>(args, "change")?, after.as_deref())?)
            }
            "sync_compare" => {
                let before: Option<SideRef> = arg(args, "before")?;
                let after: Option<SideRef> = arg(args, "after")?;
                value(host.compare(&id()?, &arg::<String>(args, "path")?, before, after)?)
            }
            "sync_versions" => {
                let before: Option<String> = arg(args, "before")?;
                value(host.versions(&id()?, &arg::<String>(args, "path")?, before.as_deref())?)
            }
            "sync_affected" => value(host.affected(&id()?, &arg::<String>(args, "token")?)?),
            "sync_restore" => value(host.restore(
                &id()?,
                &arg::<String>(args, "path")?,
                &arg::<String>(args, "version")?,
                arg(args, "currentVersion")?,
            )?),
            // for the diagnostic report: states and counts
            "diagnose" => Ok(json!(host.diagnose())),
            _ => Err(format!("unknown method: {method}")),
        }
    }
}

fn text(env: &mut JNIEnv, value: &JString) -> Option<String> {
    env.get_string(value).ok().map(String::from)
}

/// `SyncNative.start(config, bridge)`: the folders start (a sync at start). Once in a process.
#[no_mangle]
pub extern "system" fn Java_dev_pinohub_hub_sync_SyncNative_start(
    mut env: JNIEnv,
    _: JObject,
    config: JString,
    bridge: JObject,
) {
    let config = text(&mut env, &config).and_then(|text| serde_json::from_str(&text).ok());
    let bridge = env
        .get_java_vm()
        .ok()
        .zip(env.new_global_ref(bridge).ok())
        .map(|(vm, object)| Arc::new(Bridge { vm, object }));
    let (Some(config), Some(bridge)) = (config, bridge) else {
        return;
    };
    if BRIDGE.set(bridge.clone()).is_err() {
        return;
    }
    if catch_unwind(AssertUnwindSafe(|| start(config, bridge))).is_err() {
        log(true, "sync", "the sync could not start");
    }
}

/// `SyncNative.call(method, args)`: `{"ok": value}` or `{"error": message}`.
#[no_mangle]
pub extern "system" fn Java_dev_pinohub_hub_sync_SyncNative_call(
    mut env: JNIEnv,
    _: JObject,
    method: JString,
    args: JString,
) -> jstring {
    let method = text(&mut env, &method).unwrap_or_default();
    let args: Value = text(&mut env, &args)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let answer = catch_unwind(AssertUnwindSafe(|| match APP.get() {
        Some(app) => app.call(&method, &args),
        None => Err("同期を開始できません".into()),
    }))
    .unwrap_or_else(|_| Err("同期の処理に失敗しました".into()));
    let answer = match answer {
        Ok(value) => json!({ "ok": value }),
        Err(message) => json!({ "error": message }),
    };
    env.new_string(answer.to_string())
        .map(JString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}
