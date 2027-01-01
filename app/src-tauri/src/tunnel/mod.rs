//! The tailnet on a PC (Linux and Windows): pinohub runs the core (sing-box with the tailscale endpoint, the same as
//! Android's, built by core/build.sh) as a child process while it lives, in the tray included. The PC needs no
//! Tailscale of its own: the core is the tailnet node (development/tunnel.md, "PC").
//!
//! It is a local proxy: SOCKS5/HTTP on `127.0.0.1:<port>`, which needs no privilege. pinohub's own connection to the
//! server goes through it (`server/link.rs`, by [`Route`]).
//!
//! The tailnet's addresses are also routed into a tun device, so any program (ssh, SMB, ...) reaches the tailnet (the
//! other apps use the OS network). That needs a privilege: on Linux the core has CAP_NET_ADMIN (the .deb's postinst
//! gives it; Pinohub is shipped as a .deb only), and the core is a child process; on Windows the core runs elevated as
//! a scheduled task that the user approved once (`elevated.rs`). Without the privilege the core runs as the proxy
//! only, and the status says why.
//!
//! The state comes from the core's own command `sing-box api tailscale status`, asked of the `api` service the
//! config has on a local port (the secret and the ports are made at each start).
//!
//! When the core is not there (a development build without `scripts/fetch-core.sh --desktop`) or switched off, the
//! route is [`Route::Direct`]: the OS's own network, so an OS's Tailscale still works as before.

mod config;
mod elevated;
#[cfg(windows)]
pub(crate) use elevated::run_elevated;
#[cfg(windows)]
pub(crate) use elevated::administrator;
pub(crate) use elevated::PROTECT_FOLDER;

use crate::data::{self, store};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::State;
use tauri_kit::session_end;
use tokio::process::Command;
use tokio::sync::watch;

const MIN_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// A run this long was a good one: the next failure starts the waiting over.
const GOOD_RUN: Duration = Duration::from_secs(60);
/// How often the state is asked: quickly while the node is coming up or needs the user, slowly while it runs.
const POLL_STARTING: Duration = Duration::from_secs(1);
const POLL_LOGIN: Duration = Duration::from_secs(2);
const POLL_RUNNING: Duration = Duration::from_secs(15);
const POLL_TIMEOUT: Duration = Duration::from_secs(8);
const SECTION: &str = "tunnel";

/// How the PC's own network traffic of pinohub (the server) goes out.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// The OS's network.
    Direct,
    /// Through the core's SOCKS5 proxy on `127.0.0.1:<port>`.
    Proxy(u16),
    /// The core is meant to carry it but cannot yet: why.
    Waiting(String),
}

/// What the user chooses (the settings file's `tunnel`; the same words as the screen's).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    /// Use the core. Always on for the user (no switch, not stored: an old `enabled: false` in the file is
    /// ignored); the tests turn it off to keep the loop idle.
    #[serde(skip)]
    pub enabled: bool,
    /// The node's name on the tailnet. Empty: `pinohub-<this PC's name>`.
    pub hostname: String,
    /// A Tailscale auth key (`tskey-…`). Empty: sign in at the link the core gives.
    pub auth_key: String,
    /// Another control server (Headscale). Empty: Tailscale's.
    pub control_url: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: true,
            hostname: String::new(),
            auth_key: String::new(),
            control_url: String::new(),
        }
    }
}

impl Options {
    /// What is saved, tidied as the screen saves it: a value written by hand is the same at a start (and to the
    /// approval of the elevated core) as after an edit. One that cannot be tidied is read as it is.
    fn read() -> Self {
        let saved: Self = store::section(SECTION)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let options = saved.clone().cleaned().unwrap_or(saved);
        crate::diag::remember_secret(&options.auth_key);
        crate::diag::remember_control_url(&options.control_url);
        options
    }

    fn cleaned(mut self) -> Result<Self, String> {
        self.hostname = self.hostname.trim().to_owned();
        self.auth_key = self.auth_key.trim().to_owned();
        self.control_url = self.control_url.trim().trim_end_matches('/').to_owned();
        let is_url =
            self.control_url.starts_with("https://") || self.control_url.starts_with("http://");
        if !self.control_url.is_empty() && !is_url {
            return Err(
                "コントロールサーバーには http:// または https:// の URL を入力してください".into(),
            );
        }
        Ok(self)
    }

    fn node_name(&self) -> String {
        if self.hostname.is_empty() {
            config::default_hostname(&crate::device_name::os_name())
        } else {
            self.hostname.clone()
        }
    }
}

/// The state as the screen reads it (native.ts `TunnelStatus`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatus {
    pub enabled: bool,
    /// `off` (switched off), `missing` (no core in this build), `starting`, `login` (the user must sign in),
    /// `approval` (the tailnet's admin must approve), `running`, `error` (the core stopped; it is started again),
    /// `conflict` (the OS's Tailscale is running: the core waits until it stops, the OS's network is used).
    /// `starting` etc. are the core's own.
    pub state: &'static str,
    /// The node's name on the tailnet.
    pub hostname: String,
    /// The tailnet's name, once known.
    pub network: String,
    /// Where to sign in (state `login`).
    pub auth_url: String,
    /// Why the core stopped (state `error`).
    pub error: String,
    /// The tun device (the other applications): `off` (no core to make it), `on`, `setup` (Windows: administrator
    /// rights are needed), `outdated` (Windows: the core set up before runs, administrator rights are needed to
    /// update it), `unavailable` (see `tun_note`). Empty until it is decided.
    pub tun: &'static str,
    pub tun_note: String,
    /// This device's address on the tailnet and the other devices (state `running`).
    pub self_ip: String,
    /// Its full name on the tailnet (`host.tail1234.ts.net`).
    pub self_dns: String,
    pub peers: Vec<Peer>,
}

/// What the status says of the tun device.
struct Tun {
    state: &'static str,
    note: String,
}

/// How the core is run this time.
#[derive(Debug, Clone, PartialEq)]
enum Plan {
    /// A child process, the proxy only (no privilege).
    Proxy,
    /// A child process with the tun device (Linux, the core has the capability).
    ChildTun,
    /// Windows: the elevated task that the approval set up.
    #[cfg_attr(not(windows), allow(dead_code))]
    Elevated(elevated::Installed),
}

/// The core and what is known of it (cheap to clone).
#[derive(Clone)]
pub struct Tunnel {
    inner: Arc<Inner>,
}

struct Inner {
    status: Mutex<TunnelStatus>,
    #[cfg(windows)]
    approval_needed: watch::Sender<bool>,
    options: watch::Sender<Options>,
    route: watch::Sender<Route>,
    /// Marked whenever the status was written.
    changes: watch::Sender<()>,
    /// The running core's process ID, to end it when pinohub exits.
    pid: Mutex<Option<u32>>,
    /// The core runs as the elevated task (Windows), not as a child.
    elevated: AtomicBool,
    /// An update is about to replace the core's program: until then the core is not started. Pinohub that still runs
    /// then was not replaced.
    held: watch::Sender<Option<Instant>>,
    /// Why the tun device could not be made (the core ended at once with it): not tried again until `TUN_RETRY`
    /// has passed, the options change or the administrator rights are given.
    tun_failed: Mutex<Option<TunFailure>>,
    /// A tun device that was given up is being tried again: until the core is up with it, or it is given up again,
    /// the status goes on saying of it what it said, so that the screen's row does not go and come back.
    tun_retrying: AtomicBool,
}

#[derive(Debug, Clone)]
struct TunFailure {
    why: String,
    /// When to try again; `None` when trying would not help (no privilege).
    retry_at: Option<Instant>,
}

impl TunFailure {
    fn new(why: String) -> Self {
        let retry_at = (!no_privilege(&why)).then(|| Instant::now() + TUN_RETRY);
        Self { why, retry_at }
    }
}

impl Tunnel {
    pub fn start(on_setup_needed: impl FnOnce() + Send + 'static) -> Self {
        let options = Options::read();
        let setup_notice = Some((options.clone(), on_setup_needed));
        let core = core_path();
        let route = initial_route(&options, core.is_some());
        let status = TunnelStatus {
            enabled: options.enabled,
            state: if !options.enabled {
                "off"
            } else if core.is_none() {
                "missing"
            } else {
                "starting"
            },
            hostname: options.node_name(),
            ..Default::default()
        };
        let (options_tx, options_rx) = watch::channel(options);
        let tunnel = Self {
            inner: Arc::new(Inner {
                status: Mutex::new(status),
                #[cfg(windows)]
                approval_needed: watch::channel(false).0,
                options: options_tx,
                route: watch::channel(route).0,
                changes: watch::channel(()).0,
                pid: Mutex::new(None),
                elevated: AtomicBool::new(false),
                held: watch::channel(None).0,
                tun_failed: Mutex::new(None),
                tun_retrying: AtomicBool::new(false),
            }),
        };
        tauri::async_runtime::spawn(run(tunnel.clone(), options_rx, setup_notice));
        tunnel
    }

    pub fn status(&self) -> TunnelStatus {
        self.inner
            .status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub fn approval_needed(&self) -> watch::Receiver<bool> {
        self.inner.approval_needed.subscribe()
    }

    /// How the server is reached now, and when that changes.
    pub fn route(&self) -> watch::Receiver<Route> {
        self.inner.route.subscribe()
    }

    /// When [`Tunnel::status`] may have changed.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.inner.changes.subscribe()
    }

    pub fn options(&self) -> Options {
        self.inner.options.borrow().clone()
    }

    fn set_options(&self, options: Options) -> Result<(), String> {
        let options = options.cleaned()?;
        let value = serde_json::to_value(&options).map_err(|e| e.to_string())?;
        store::set_section(SECTION, value)?;
        self.use_options(options);
        Ok(())
    }

    fn use_options(&self, options: Options) {
        self.forget_tun_failure();
        crate::diag::remember_secret(&options.auth_key);
        crate::diag::remember_control_url(&options.control_url);
        self.inner.options.send_if_modified(|current| {
            let changed = *current != options;
            *current = options;
            changed
        });
    }

    /// settings.jsonc changed: the core starts again when its options differ.
    pub fn follow_settings(&self) {
        let Ok(mut options) = Options::read().cleaned() else {
            return;
        };
        let changed = {
            let current = self.inner.options.borrow();
            options.enabled = current.enabled;
            *current != options
        };
        if changed {
            self.use_options(options);
        }
    }

    /// Makes the loop look again (the privilege was approved or taken away).
    fn kick(&self) {
        self.forget_tun_failure();
        self.inner.options.send_modify(|_| {});
    }

    /// The user did something about it (the options, the approval): the tun device is tried, and what is decided
    /// of it is said at once.
    fn forget_tun_failure(&self) {
        if let Ok(mut failed) = self.inner.tun_failed.lock() {
            *failed = None;
        }
        self.inner.tun_retrying.store(false, Ordering::Relaxed);
    }

    /// The screen still offers the approval while a given-up tun device is tried again (`tun_retrying`).
    fn approval_offered_while_retrying(&self) -> bool {
        self.inner.tun_retrying.load(Ordering::Relaxed) && needs_approval(self.status().tun)
    }

    /// Ends the core now (pinohub is exiting; the child would not outlive it for long, but not on its own).
    pub fn stop_now(&self) {
        self.end_core(self.take_core());
    }

    /// The running core, for the one caller that ends it: whether it is the elevated task, and its child process.
    fn take_core(&self) -> (bool, Option<u32>) {
        forget_dns_suffix();
        let elevated = self.inner.elevated.swap(false, Ordering::Relaxed);
        let pid = self.inner.pid.lock().ok().and_then(|mut p| p.take());
        (elevated, pid)
    }

    fn end_core(&self, (elevated, pid): (bool, Option<u32>)) {
        #[cfg(windows)]
        if elevated {
            elevated::stop();
        }
        #[cfg(not(windows))]
        let _ = elevated;
        if let Some(pid) = pid {
            kill_process(pid);
            // While the Windows session ends nothing ends it here (Windows does): the next start looks again
            if !session_end::ending() {
                if let Ok(paths) = Paths::new() {
                    paths.forget_pid();
                }
            }
        }
    }

    /// Ends the core for an update that is about to replace its program. It starts again only when Pinohub still runs
    /// after `grace`: the update did not end it.
    pub fn stop_for_update(&self, grace: Duration) {
        // Taken before `held` wakes the loop, which then finds nothing to end: this call returns only once the core
        // has ended, and the installer is started after it
        let core = self.take_core();
        // Before the core ends: the loop would start it again
        self.inner.held.send_replace(Some(Instant::now() + grace));
        self.end_core(core);
    }

    fn set_status(&self, change: impl FnOnce(&mut TunnelStatus)) {
        if let Ok(mut s) = self.inner.status.lock() {
            change(&mut s);
            #[cfg(windows)]
            self.inner.approval_needed.send_if_modified(|needed| {
                let before = *needed;
                *needed = needs_approval(s.tun);
                *needed != before
            });
        }
        // After the lock is let go: a listener reads the status
        self.inner.changes.send_modify(|_| {});
    }

    fn set_route(&self, route: Route) {
        self.inner.route.send_if_modified(|current| {
            let changed = *current != route;
            *current = route;
            changed
        });
    }
}

pub fn proxy_url(port: u16) -> String {
    format!("socks5h://127.0.0.1:{port}")
}

/// For `session_end_test.rs`: the ways of the tunnel that start a process, after Windows asked whether the session may
/// end.
#[cfg(all(test, windows))]
pub(crate) fn everything_that_starts_a_process() {
    // The loop waits, and starts no core
    let tunnel = Tunnel::start(|| {});
    std::thread::sleep(Duration::from_secs(2));
    // The end of Pinohub, with the elevated core and a child of its own
    tunnel.inner.elevated.store(true, Ordering::Relaxed);
    *tunnel.inner.pid.lock().unwrap() = Some(std::process::id());
    tunnel.stop_now();
    // The checks and what follows them
    assert!(!os_tailscale());
    assert_eq!(elevated::state(), "");
    assert!(elevated::start().is_err());
    elevated::set_dns_suffix();
    assert!(elevated::run_elevated("exit 0").is_err());
    assert!(elevated::identity().is_err());
    assert!(!runs_as_core(std::process::id()));
    let core = Path::new("cmd.exe");
    tauri::async_runtime::block_on(async {
        assert!(ask(core, 1, "secret").await.is_err());
        assert!(api_text(core, 1, "secret", &["peers"]).await.is_none());
    });
}

fn initial_route(options: &Options, core: bool) -> Route {
    if options.enabled && core {
        Route::Waiting(MSG_STARTING.into())
    } else {
        Route::Direct
    }
}

const MSG_STARTING: &str = "tailnet に接続中";
const MSG_LOGIN: &str = "tailnet のログイン待ち";
const MSG_APPROVAL: &str = "サーバーの管理者にお問い合わせください";
const MSG_RESTART: &str = "tailnet を再起動中";

#[cfg(windows)]
pub fn notify_setup_needed(app: tauri::AppHandle) {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_notification::NotificationExt;
        if let Err(e) = app
            .notification()
            .builder()
            .title("Pinohub")
            .body("管理者権限が必要")
            .show()
        {
            crate::diag::warn(
                "tunnel",
                &format!("cannot show the administrator approval notification: {e}"),
            );
        }
    });
}

#[tauri::command]
pub fn tunnel_status(tunnel: State<'_, Tunnel>) -> TunnelStatus {
    tunnel.status()
}

#[tauri::command]
pub fn tunnel_options(tunnel: State<'_, Tunnel>) -> Options {
    tunnel.options()
}

#[tauri::command]
pub fn set_tunnel_options(tunnel: State<'_, Tunnel>, options: Options) -> Result<(), String> {
    tunnel.set_options(options)
}

/// Windows: sets the elevated core up (administrator rights, asked once) for the app's core and the options as they
/// are now. Nothing is asked when it is set up for them already, or when the rights would not help.
#[tauri::command]
pub async fn tunnel_setup(tunnel: State<'_, Tunnel>) -> Result<(), String> {
    let t = tunnel.inner().clone();
    let options = t.options();
    let inner = t.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        if let Some(core) = core_path() {
            let node = options.node_name();
            if !inner.approval_offered_while_retrying()
                && !needs_approval(decide(&inner, &options, &core, &node).1.state)
            {
                return Ok(());
            }
        }
        setup(&options)
    })
    .await
    .map_err(|e| e.to_string())?;
    // A script that failed half way may have left the core stopped: decide again, unless nothing ran at all
    if !matches!(&result, Err(e) if e == elevated::DECLINED) {
        t.kick();
    }
    result
}

/// Stops the OS's Tailscale (administrator rights are asked). It is not disabled: it starts again at the next boot,
/// and the core waits for it to stop again.
#[tauri::command]
pub async fn tunnel_stop_os_tailscale(tunnel: State<'_, Tunnel>) -> Result<(), String> {
    let t = tunnel.inner().clone();
    tauri::async_runtime::spawn_blocking(stop_os_tailscale)
        .await
        .map_err(|e| e.to_string())??;
    t.kick();
    Ok(())
}

#[cfg(windows)]
fn stop_os_tailscale() -> Result<(), String> {
    elevated::run_elevated(&elevated::stop_os_tailscale_script())
}

/// Linux: `pkexec` asks for the administrator's password in a dialog. The .deb's service, or the snap.
#[cfg(target_os = "linux")]
fn stop_os_tailscale() -> Result<(), String> {
    let unit = [
        "/usr/lib/systemd/system/tailscaled.service",
        "/lib/systemd/system/tailscaled.service",
        "/etc/systemd/system/tailscaled.service",
    ]
    .iter()
    .any(|p| Path::new(p).exists());
    let args: &[&str] = if !unit && Path::new("/snap/tailscale").exists() {
        &["snap", "stop", "tailscale"]
    } else {
        &["systemctl", "stop", "tailscaled"]
    };
    let out = session_end::output(std::process::Command::new("pkexec").args(args))
        .map_err(|e| format!("pkexec を実行できません（{e}）"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126) => Err("管理者権限の認証が取り消されました".into()),
        Some(127) => Err("管理者権限の認証に失敗しました".into()),
        _ => Err(String::from_utf8_lossy(&out.stderr)
            .trim()
            .chars()
            .take(240)
            .collect()),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn stop_os_tailscale() -> Result<(), String> {
    Err("この OS は未対応".into())
}

#[cfg(windows)]
fn setup(o: &Options) -> Result<(), String> {
    let (user, sid) = elevated::identity()?;
    elevated::run_elevated(&setup_script(o, &user, &sid)?)
}

/// The script that runs elevated, for the app's core and the options.
#[cfg(windows)]
fn setup_script(o: &Options, user: &str, sid: &str) -> Result<String, String> {
    let core = core_path().ok_or("この版は未対応")?;
    let layout = elevated::Layout::current().ok_or("ProgramData がありません")?;
    setup_script_in(o, user, sid, &core, &layout, &Paths::new()?)
}

/// [`setup_script`] for these folders: the node's state the user's core has is copied from `paths`.
#[cfg(any(windows, test))]
fn setup_script_in(
    o: &Options,
    user: &str,
    sid: &str,
    core: &Path,
    layout: &elevated::Layout,
    paths: &Paths,
) -> Result<String, String> {
    let node = o.node_name();
    let (proxy_port, api_port) = free_ports().map_err(|e| e.to_string())?;
    let secret = secret();
    let config = config::build(&config::Input {
        log: &layout.log,
        state_dir: &layout.state,
        hostname: &node,
        auth_key: &o.auth_key,
        control_url: &o.control_url,
        proxy_port,
        api_port,
        api_secret: &secret,
        tun: true,
    });
    let core_hash = elevated::file_hash(core).map_err(|e| e.to_string())?;
    let installed = elevated::Installed {
        fingerprint: elevated::fingerprint(&core_hash, o, &node),
        proxy_port,
        api_port,
        secret,
    };
    Ok(elevated::install_script(&elevated::Setup {
        layout,
        user,
        sid,
        source: core,
        source_hash: &core_hash,
        old_state: &paths.state,
        config_json: &serde_json::to_string(&config).map_err(|e| e.to_string())?,
        setup_json: &serde_json::to_string(&installed).map_err(|e| e.to_string())?,
    }))
}

#[cfg(not(windows))]
fn setup(_: &Options) -> Result<(), String> {
    Err("Windows のみ対応しています".into())
}

/// Where the core is: next to pinohub (Tauri puts the `externalBin` there). `PINOHUB_CORE` replaces it (a path).
fn core_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PINOHUB_CORE").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let name = if cfg!(windows) {
        "pinohub-core.exe"
    } else {
        "pinohub-core"
    };
    let path = std::env::current_exe().ok()?.parent()?.join(name);
    path.is_file().then_some(path)
}

/// The installed Linux CLI stays unprivileged; only the TUN session uses the restricted copy.
fn session_core(core: &Path, plan: &Plan) -> PathBuf {
    #[cfg(target_os = "linux")]
    if *plan == Plan::ChildTun && core == Path::new("/usr/bin/pinohub-core") {
        return PathBuf::from("/usr/lib/pinohub/pinohub-core");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = plan;
    core.to_owned()
}

/// The core's files (development/data.md). Unified folder: the config with the auth key in it and the node's state
/// among the secrets, the logs in `logs/`. Old folder: all of them in `<config dir>/pinohub/tunnel/`.
struct Paths {
    /// The core's working folder.
    dir: PathBuf,
    config: PathBuf,
    log: PathBuf,
    prev_log: PathBuf,
    stderr: PathBuf,
    pid: PathBuf,
    state: PathBuf,
    /// The config and the state are among the unified folder's secrets.
    secret: bool,
}

impl Paths {
    fn new() -> Result<Self, String> {
        let layout = data::layout().ok_or("設定のフォルダがありません")?;
        Ok(Self::of(&layout))
    }

    fn of(layout: &data::Layout) -> Self {
        let old = layout.roots.config.join("tunnel");
        let Some(app) = layout.unified() else {
            return Self {
                config: old.join("config.json"),
                log: old.join("core.log"),
                prev_log: old.join("core.prev.log"),
                stderr: old.join("core.stderr.log"),
                pid: old.join("core.pid"),
                state: old.join("tailscale"),
                secret: false,
                dir: old,
            };
        };
        let logs = app.logs_dir();
        Self {
            dir: app.cache_dir().join("core"),
            config: app.secrets_dir().join("core.json"),
            log: logs.join("core.log"),
            prev_log: logs.join("core.prev.log"),
            stderr: logs.join("core.stderr.log"),
            pid: app.local_dir().join("core.pid"),
            state: app.secrets_dir().join(store::TAILSCALE_STATE),
            secret: true,
        }
    }

    fn keep_pid(&self, pid: u32) {
        let _ = std::fs::write(&self.pid, pid.to_string());
    }

    fn forget_pid(&self) {
        let _ = std::fs::remove_file(&self.pid);
    }

    /// Makes the folders; the ones with secrets are the user's only.
    fn make_folders(&self) -> std::io::Result<()> {
        use tauri_kit::app_paths::fs::{ensure_dir, ensure_secret_dir};
        if self.secret {
            // The config's folder is `secrets/`
            if let Some(secrets) = self.config.parent() {
                ensure_secret_dir(secrets)?;
            }
            ensure_secret_dir(&self.state)?;
        } else {
            std::fs::create_dir_all(&self.state)?;
        }
        let folders = [
            Some(self.dir.as_path()),
            self.log.parent(),
            self.pid.parent(),
        ];
        for folder in folders.into_iter().flatten() {
            ensure_dir(folder)?;
        }
        Ok(())
    }
}

/// The core's logs for the diagnostic report: the user's core (the proxy) and, on Windows, the elevated one (the tun
/// device). Each with how much of its end the report takes. Only the ones that are there.
pub fn log_files() -> Vec<(&'static str, PathBuf, usize)> {
    const KB: usize = 1024;
    let mut files = Vec::new();
    if let Ok(paths) = Paths::new() {
        files.push(("core log (proxy): this run", paths.log, 48 * KB));
        files.push(("core log (proxy): the run before", paths.prev_log, 16 * KB));
        files.push(("core stderr (proxy)", paths.stderr, 16 * KB));
    }
    #[cfg(windows)]
    if let Some(layout) = elevated::Layout::current() {
        files.push((
            "core log (elevated, tun): this run",
            layout.log.clone(),
            32 * KB,
        ));
        files.push((
            "core log (elevated, tun): the run before",
            layout.dir.join("core.prev.log"),
            12 * KB,
        ));
        files.push((
            "core stderr (elevated, tun): this run",
            layout.stderr.clone(),
            12 * KB,
        ));
        files.push((
            "core stderr (elevated, tun): the run before",
            layout.dir.join("core.stderr.prev.log"),
            8 * KB,
        ));
    }
    files.retain(|(_, path, _)| path.is_file());
    files
}

fn free_ports() -> std::io::Result<(u16, u16)> {
    let a = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let b = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok((a.local_addr()?.port(), b.local_addr()?.port()))
}

/// Whether an error of `bind` says that the port is kept from this program (Windows: a reserved range, 10013). A port
/// in use is another error.
#[cfg(any(windows, test))]
fn is_reserved(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
}

/// Whether the port cannot be listened on: reserved by Windows, or (`any`) for whatever reason.
#[cfg(windows)]
fn port_is_taken(port: u16, any: bool) -> bool {
    matches!(std::net::TcpListener::bind(("127.0.0.1", port)), Err(e) if any || is_reserved(&e))
}

fn secret() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        bytes = now.to_le_bytes();
    }
    let secret: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    crate::diag::remember_secret(&secret);
    secret
}

fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Ends a process of the core that an earlier pinohub left behind (it was killed): it would share the node's
/// state with the new one.
fn kill_stale(pid_file: &Path) {
    let Some(pid) = read_pid(pid_file) else {
        return;
    };
    let _ = std::fs::remove_file(pid_file);
    kill_process(pid);
}

fn read_pid(pid_file: &Path) -> Option<u32> {
    std::fs::read_to_string(pid_file).ok()?.trim().parse().ok()
}

/// Ends the core an earlier pinohub left behind, and waits until it is gone: the node's state is copied after it, and
/// the core writes it while it runs.
pub(crate) fn stop_left_core(pid_file: &Path) -> Result<(), String> {
    let Some(pid) = read_pid(pid_file) else {
        return Ok(());
    };
    if runs_as_core(pid) {
        kill_process(pid);
        let until = Instant::now() + Duration::from_secs(5);
        while runs_as_core(pid) {
            if Instant::now() > until {
                return Err("the tailnet core left running does not end".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = std::fs::remove_file(pid_file);
    Ok(())
}

fn runs_as_core(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        let read = |file: &str| std::fs::read_to_string(format!("/proc/{pid}/{file}"));
        // `stat`: `pid (comm) state ...`; Z is a process that ended and waits to be collected
        let ended = read("stat").is_ok_and(|s| {
            s.rsplit_once(')')
                .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
        });
        !ended && read("comm").is_ok_and(|n| n.trim().starts_with("pinohub-core"))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        session_end::output(
            std::process::Command::new("tasklist")
                .args([
                    "/FI",
                    &format!("PID eq {pid}"),
                    "/FI",
                    "IMAGENAME eq pinohub-core.exe",
                    "/NH",
                ])
                .creation_flags(0x0800_0000),
        )
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("pinohub-core.exe"))
    }
}

/// Ends the core's process `pid`, only if it is the core (the ID may have gone to another program since).
fn kill_process(pid: u32) {
    #[cfg(target_os = "linux")]
    {
        // `comm` (not `exe`: a core with a capability is not dumpable, and its `exe` is not ours to read)
        let is_core = std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .is_ok_and(|n| n.trim().starts_with("pinohub-core"));
        if is_core {
            let _ = session_end::status(
                std::process::Command::new("kill").args(["-KILL", &pid.to_string()]),
            );
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = session_end::status(
            std::process::Command::new("taskkill")
                .args([
                    "/PID",
                    &pid.to_string(),
                    "/FI",
                    "IMAGENAME eq pinohub-core.exe",
                    "/F",
                ])
                .creation_flags(0x0800_0000),
        );
    }
}

fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(body)
}

fn last_line(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let offset = file.metadata().ok()?.len().saturating_sub(4096);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.take(4096).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let line = text.lines().rev().find(|l| !l.trim().is_empty())?;
    Some(line.trim().chars().take(240).collect())
}

async fn run(
    tunnel: Tunnel,
    mut options: watch::Receiver<Options>,
    mut setup_notice: Option<(Options, impl FnOnce() + Send + 'static)>,
) {
    let mut backoff = MIN_BACKOFF;
    // Runs with the tun device that ended at once, one after another
    let mut quick_ends = 0;
    let mut held = tunnel.inner.held.subscribe();
    loop {
        crate::session_goes_on().await;
        update_given_up(&mut held).await;
        let o = options.borrow_and_update().clone();
        let node = o.node_name();
        let core = match (o.enabled, core_path()) {
            (true, Some(core)) => core,
            (enabled, _) => {
                end_leftover_task().await;
                tunnel.set_status(|s| {
                    *s = TunnelStatus {
                        enabled,
                        state: if enabled { "missing" } else { "off" },
                        hostname: node,
                        tun: "off",
                        ..Default::default()
                    }
                });
                tunnel.set_route(Route::Direct);
                tokio::select! {
                    changed = options.changed() => {
                        if changed.is_err() {
                            return;
                        }
                    }
                    _ = crate::device_name::follow_os_tailscale() => {}
                }
                continue;
            }
        };
        // The OS's Tailscale and this core take the same addresses (and the DNS): only one can be used. The OS's
        // is the one that is running, so the core waits, and the traffic goes through the OS's network.
        if tauri::async_runtime::spawn_blocking(os_tailscale)
            .await
            .unwrap_or(false)
        {
            end_leftover_task().await;
            tunnel.set_status(|s| {
                *s = TunnelStatus {
                    enabled: true,
                    state: "conflict",
                    hostname: node,
                    tun: "off",
                    ..Default::default()
                }
            });
            tunnel.set_route(Route::Direct);
            tokio::select! {
                _ = os_tailscale_changes(true) => {}
                changed = options.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                _ = crate::device_name::follow_os_tailscale() => {}
            }
            continue;
        }
        let (plan, tun) = decide(&tunnel, &o, &core, &node);
        if !matches!(plan, Plan::Elevated(_)) {
            end_leftover_task().await;
        }
        let retrying = tunnel.inner.tun_retrying.load(Ordering::Relaxed);
        tunnel.set_status(|s| {
            // Tried again: what was said of the given-up device stays until `apply` finds the core up
            let (shown, note) = if retrying && matches!(s.tun, "setup" | "unavailable") {
                (s.tun, std::mem::take(&mut s.tun_note))
            } else {
                (tun.state, tun.note.clone())
            };
            *s = TunnelStatus {
                enabled: true,
                state: "starting",
                hostname: node,
                tun: shown,
                tun_note: note,
                ..Default::default()
            }
        });
        // At launch only (a change made on the screen asks by itself), and not before the first-run setup, which asks
        if let Some((saved, notify)) = setup_notice.take() {
            #[cfg(windows)]
            if saved == o && needs_approval(tun.state) && store::onboarded() {
                let hash = elevated::file_hash(&core).unwrap_or_default();
                if first_notice(&elevated::fingerprint(&hash, &o, &o.node_name())) {
                    notify();
                }
            }
            #[cfg(not(windows))]
            let _ = (saved, notify);
        }
        tunnel.set_route(Route::Waiting(MSG_STARTING.into()));
        let started = Instant::now();
        // Starting a scheduled task cannot be cancelled by dropping a future. Complete the start before
        // selecting so that a settings change or a Tailscale conflict can always stop that task again.
        let why = match start_session(&tunnel, &plan).await {
            Ok(()) => tokio::select! {
                // In this order: a core that an update ends is not one that stopped by itself
                biased;
                _ = update_asked(&mut held) => None,
                why = session(&tunnel, &core, &o, &plan, &tun) => Some(why),
                _ = os_tailscale_changes(false) => None,
                _ = options.changed() => None,
                _ = tun_retry_due(&tunnel) => None,
            },
            Err(why) => Some(why),
        };
        let stopping = tunnel.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || stopping.stop_now()).await;
        // Nothing to say of a core that ends while the Windows session ends (Windows ends it, and what would ask of it
        // is not started)
        let Some(why) = why.filter(|_| !session_end::ending()) else {
            backoff = MIN_BACKOFF;
            quick_ends = 0;
            continue;
        };
        crate::diag::warn_change("tunnel", &format!("the tailnet core stopped: {why}"));
        let tries = match plan {
            Plan::Proxy => None,
            Plan::ChildTun => Some(1),
            // A task can fail to start once for a passing reason, and there is no other way back than a restart
            Plan::Elevated(_) => Some(ELEVATED_TRIES),
        };
        if started.elapsed() >= TUN_GRACE {
            quick_ends = 0;
        } else if let Some(tries) = tries {
            quick_ends += 1;
            if quick_ends >= tries {
                // It ends at once with the tun device: no privilege (or no device). Decide again without it.
                quick_ends = 0;
                if let Ok(mut failed) = tunnel.inner.tun_failed.lock() {
                    *failed = Some(TunFailure::new(why));
                }
                // Given up (again): what is decided now is said
                tunnel.inner.tun_retrying.store(false, Ordering::Relaxed);
                continue;
            }
        }
        tunnel.set_status(|s| {
            s.state = "error";
            s.error = why;
            s.auth_url.clear();
            s.self_ip.clear();
            s.self_dns.clear();
            s.peers.clear();
        });
        tunnel.set_route(Route::Waiting(MSG_RESTART.into()));
        if started.elapsed() >= GOOD_RUN {
            backoff = MIN_BACKOFF;
        }
        let wait = backoff;
        backoff = (backoff * 2).min(MAX_BACKOFF);
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            changed = options.changed() => {
                if changed.is_err() {
                    return;
                }
                backoff = MIN_BACKOFF;
            }
        }
    }
}

/// Whether the OS's own Tailscale is running (a tun device of ours would take the same addresses). The tests set
/// `PINOHUB_OS_TAILSCALE` (`1` or `0`).
fn os_tailscale() -> bool {
    if let Ok(v) = std::env::var("PINOHUB_OS_TAILSCALE") {
        return v == "1";
    }
    #[cfg(target_os = "linux")]
    {
        // tailscaled's device (the .deb's and the snap's alike)
        Path::new("/sys/class/net/tailscale0").exists()
    }
    #[cfg(windows)]
    {
        elevated::service_running("Tailscale")
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        false
    }
}

/// Returns when the OS's Tailscale is no longer as it was (`before`).
async fn os_tailscale_changes(before: bool) {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let now = tauri::async_runtime::spawn_blocking(os_tailscale)
            .await
            .unwrap_or(before);
        if now != before {
            return;
        }
    }
}

/// A core that ends this soon after it started with the tun device had none to use.
const TUN_GRACE: Duration = Duration::from_secs(20);
/// How many times in a row the elevated core may end at once before it is given up.
const ELEVATED_TRIES: u32 = 3;
/// A tun device that was given up is tried again this much later: what was in the way may have passed (a device
/// that was not ready after a sleep, a port another program held).
const TUN_RETRY: Duration = if cfg!(all(test, target_os = "linux")) {
    Duration::from_secs(5)
} else {
    Duration::from_secs(600)
};

/// Returns once an update holds the core down.
async fn update_asked(held: &mut watch::Receiver<Option<Instant>>) {
    // Fails only without the sender, which the loop's tunnel holds
    let _ = held
        .wait_for(|until| until.is_some_and(|at| at > Instant::now()))
        .await;
}

/// Returns once no update holds the core down: at once unless one was asked for.
async fn update_given_up(held: &mut watch::Receiver<Option<Instant>>) {
    loop {
        let until = *held.borrow_and_update();
        let Some(at) = until.filter(|at| *at > Instant::now()) else {
            return;
        };
        tokio::select! {
            _ = tokio::time::sleep_until(at.into()) => {}
            _ = held.changed() => {}
        }
    }
}

/// Returns when the tun device that was given up is to be tried again (never when there is none).
async fn tun_retry_due(tunnel: &Tunnel) {
    let due = tunnel
        .inner
        .tun_failed
        .lock()
        .ok()
        .and_then(|f| f.as_ref().and_then(|f| f.retry_at));
    let Some(at) = due else {
        return std::future::pending().await;
    };
    tokio::time::sleep_until(at.into()).await;
    if let Ok(mut failed) = tunnel.inner.tun_failed.lock() {
        *failed = None;
    }
    tunnel.inner.tun_retrying.store(true, Ordering::Relaxed);
}

/// Whether the state of the tun device is one the administrator rights would change.
pub(crate) fn needs_approval(tun: &str) -> bool {
    matches!(tun, "setup" | "outdated")
}

/// Whether to notify that administrator rights are needed: once for each thing to approve, not at every start.
#[cfg(any(windows, test))]
fn first_notice(what: &str) -> bool {
    if store::notice().as_deref() == Some(what) {
        return false;
    }
    let _ = store::set_notice(what);
    true
}

const NOTE_UNAVAILABLE: &str = "他のアプリケーションは tailnet に接続できません";

/// Whether the core said it was not allowed (Linux: no capability on it, or the user may not run it).
fn no_privilege(why: &str) -> bool {
    let lower = why.to_lowercase();
    cfg!(target_os = "linux")
        && (lower.contains("permission denied") || lower.contains("not permitted"))
}

/// Linux: one sentence on why the other applications cannot use the tailnet (the core's own words are in the log).
#[cfg(any(target_os = "linux", test))]
fn unavailable_note(why: &str) -> &'static str {
    if no_privilege(why) {
        "管理者権限がないため、他のアプリケーションは tailnet に接続できません"
    } else {
        NOTE_UNAVAILABLE
    }
}

fn decide(tunnel: &Tunnel, o: &Options, core: &Path, node: &str) -> (Plan, Tun) {
    let failed = tunnel.inner.tun_failed.lock().ok().and_then(|f| f.clone());
    let unavailable = |note: String| {
        (
            Plan::Proxy,
            Tun {
                state: "unavailable",
                note,
            },
        )
    };
    #[cfg(target_os = "linux")]
    {
        let _ = (core, node, o);
        if let Some(failure) = failed {
            return unavailable(unavailable_note(&failure.why).into());
        }
        (
            Plan::ChildTun,
            Tun {
                state: "on",
                note: String::new(),
            },
        )
    }
    #[cfg(windows)]
    {
        let Some(layout) = elevated::Layout::current() else {
            return unavailable("ProgramData がありません".into());
        };
        let installed = elevated::installed(&layout);
        let failed = failed.is_some();
        // Windows reserves ranges of ports (Hyper-V, WSL, Docker) and moves them at a restart: the core cannot listen
        // on a port in one, and ends at once. After it did end at once, a port that another program holds counts too.
        // While the task runs, its own ports are in use, which is neither.
        let ports_taken = installed.as_ref().is_some_and(|i| {
            port_is_taken(i.proxy_port, failed) || port_is_taken(i.api_port, failed)
        }) && elevated::state() != "Running";
        if ports_taken {
            crate::diag::warn(
                "tunnel",
                "a port of the elevated core cannot be used: set it up again",
            );
        }
        let app_core = elevated::file_hash(core).unwrap_or_default();
        let elevated_core = elevated::file_hash(&layout.exe).ok();
        let choice = elevated::choose(elevated::Facts {
            administrator: elevated::administrator(),
            installed,
            app_core: &app_core,
            elevated_core: elevated_core.as_deref(),
            options: o,
            node,
            other_user: elevated::of_another_user(&layout),
            ports_taken,
            failed,
            task_missing: failed && elevated::state() == "Missing",
        });
        let tun = |state| Tun {
            state,
            note: String::new(),
        };
        match choice {
            elevated::Choice::Current(installed) => (Plan::Elevated(installed), tun("on")),
            elevated::Choice::Outdated(installed) => (Plan::Elevated(installed), tun("outdated")),
            elevated::Choice::Approval => (Plan::Proxy, tun("setup")),
            elevated::Choice::NotAdministrator => unavailable(
                "このユーザーは管理者でないため、他のアプリケーションは tailnet に接続できません"
                    .into(),
            ),
            elevated::Choice::Failed => unavailable(NOTE_UNAVAILABLE.into()),
            elevated::Choice::OtherUser => unavailable(
                "別のユーザーがこの PC で設定しているため、他のアプリケーションは tailnet に接続できません"
                    .into(),
            ),
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (failed, core, node, o);
        unavailable("この OS は未対応".into())
    }
}

/// The elevated core that an earlier run left (Windows) ends when the core runs another way.
async fn end_leftover_task() {
    #[cfg(windows)]
    if elevated::Layout::current().is_some_and(|l| elevated::installed(&l).is_some()) {
        let _ = tauri::async_runtime::spawn_blocking(elevated::stop).await;
    }
}

/// Starts the task before the cancellable part of the session, if the core runs elevated.
async fn start_session(tunnel: &Tunnel, plan: &Plan) -> Result<(), String> {
    #[cfg(windows)]
    if matches!(plan, Plan::Elevated(_)) {
        tauri::async_runtime::spawn_blocking(elevated::start)
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("tailnet の接続を起動できません（{e}）"))?;
        tunnel.inner.elevated.store(true, Ordering::Relaxed);
    }
    #[cfg(not(windows))]
    let _ = (tunnel, plan);
    Ok(())
}

/// One run of the core, until it ends; returns why. `tun` is what this run was decided to be.
async fn session(tunnel: &Tunnel, core: &Path, o: &Options, plan: &Plan, tun: &Tun) -> String {
    if let Plan::Elevated(installed) = plan {
        return session_elevated(tunnel, core, installed, tun).await;
    }
    let paths = match Paths::new() {
        Ok(p) => p,
        Err(e) => return e,
    };
    let (proxy_port, api_port) = match free_ports() {
        Ok(p) => p,
        Err(e) => return format!("ポートを確保できません（{e}）"),
    };
    let secret = secret();
    let with_tun = *plan == Plan::ChildTun;
    if let Err(e) = prepare(&paths, o, proxy_port, api_port, &secret, with_tun) {
        return format!("設定を書けません（{e}）");
    }
    let stderr = match std::fs::File::create(&paths.stderr) {
        Ok(f) => Stdio::from(f),
        Err(_) => Stdio::null(),
    };
    let mut cmd = Command::new(session_core(core, plan));
    cmd.arg("run")
        .arg("-c")
        .arg(&paths.config)
        .arg("-D")
        .arg(&paths.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .kill_on_drop(true);
    no_window(&mut cmd);
    let mut child = match session_end::check().and_then(|()| cmd.spawn()) {
        Ok(c) => c,
        Err(e) => return format!("tailnet の接続を起動できません（{e}）"),
    };
    if let Some(pid) = child.id() {
        if let Ok(mut p) = tunnel.inner.pid.lock() {
            *p = Some(pid);
        }
        paths.keep_pid(pid);
    }
    crate::diag::info_change(
        "tunnel",
        &format!("the tailnet core runs (proxy 127.0.0.1:{proxy_port}, tun: {with_tun})"),
    );

    let mut wait = POLL_STARTING;
    loop {
        tokio::select! {
            exit = child.wait() => {
                if let Ok(mut pid) = tunnel.inner.pid.lock() {
                    *pid = None;
                }
                paths.forget_pid();
                let said = last_line(&paths.stderr).or_else(|| last_line(&paths.log));
                let code = match exit {
                    Ok(s) => s.code().map(|c| format!("終了コード {c}")).unwrap_or_else(|| "シグナルで終了".into()),
                    Err(e) => e.to_string(),
                };
                return match said {
                    Some(line) => format!("{code}: {line}"),
                    None => code,
                };
            }
            _ = tokio::time::sleep(wait) => {
                let backend = ask(core, api_port, &secret).await;
                wait = apply(tunnel, backend, proxy_port, tun);
            }
        }
    }
}

/// Watches the elevated core (Windows) through its API and the task's state.
#[cfg(windows)]
async fn session_elevated(
    tunnel: &Tunnel,
    core: &Path,
    installed: &elevated::Installed,
    tun: &Tun,
) -> String {
    let Some(layout) = elevated::Layout::current() else {
        return "ProgramData がありません".into();
    };
    crate::diag::remember_secret(&installed.secret);
    crate::diag::info_change(
        "tunnel",
        &format!(
            "the elevated tailnet core runs (proxy 127.0.0.1:{}, tun)",
            installed.proxy_port
        ),
    );
    let started = Instant::now();
    let mut wait = POLL_STARTING;
    loop {
        tokio::time::sleep(wait).await;
        match ask(core, installed.api_port, &installed.secret).await {
            Ok(backend) => wait = apply(tunnel, Ok(backend), installed.proxy_port, tun),
            Err(e) => {
                wait = POLL_STARTING;
                // The task's state cannot be asked while the Windows session ends: what is known stays
                if session_end::ending() {
                    continue;
                }
                let state = tauri::async_runtime::spawn_blocking(elevated::state)
                    .await
                    .unwrap_or_default();
                // It had time to start, and the task is not running: the core ended
                if state != "Running" && started.elapsed() > Duration::from_secs(3) {
                    let said = last_line(&layout.stderr)
                        .or_else(|| last_line(&layout.log))
                        .unwrap_or(e);
                    return format!("tailnet の接続が停止しました（タスクの状態 {state}）: {said}");
                }
            }
        }
    }
}

#[cfg(not(windows))]
async fn session_elevated(_: &Tunnel, _: &Path, _: &elevated::Installed, _: &Tun) -> String {
    "この OS は未対応".into()
}

/// Makes the folder and the config, and moves the last run's log aside.
fn prepare(
    paths: &Paths,
    o: &Options,
    proxy_port: u16,
    api_port: u16,
    secret: &str,
    tun: bool,
) -> Result<(), String> {
    paths.make_folders().map_err(|e| e.to_string())?;
    kill_stale(&paths.pid);
    let _ = std::fs::rename(&paths.log, &paths.prev_log);
    let node = o.node_name();
    let config = config::build(&config::Input {
        log: &paths.log,
        state_dir: &paths.state,
        hostname: &node,
        auth_key: &o.auth_key,
        control_url: &o.control_url,
        proxy_port,
        api_port,
        api_secret: secret,
        tun,
    });
    let body = serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?;
    write_private(&paths.config, &body).map_err(|e| e.to_string())
}

/// Takes what the core said of the tailnet; returns how long to wait before asking again.
fn apply(
    tunnel: &Tunnel,
    backend: Result<Backend, String>,
    proxy_port: u16,
    tun: &Tun,
) -> Duration {
    // Not answering (the core is still starting) is not a state: what is known stays
    let Ok(backend) = backend else {
        forget_dns_suffix();
        return POLL_STARTING;
    };
    let before = tunnel.inner.route.borrow().clone();
    let (state, route) = classify(&backend, &before, proxy_port);
    // The core is up: a tun device tried again did not stop it, so what this run was decided to be is said
    let up = matches!(state, "running" | "login" | "approval");
    if up {
        tunnel.inner.tun_retrying.store(false, Ordering::Relaxed);
    }
    tunnel.set_status(|s| {
        s.state = state;
        if up {
            s.tun = tun.state;
            s.tun_note.clone_from(&tun.note);
        }
        s.network = backend.network.clone();
        s.self_ip = backend.self_ip.clone();
        s.self_dns = backend.self_dns.clone();
        s.peers = backend.peers.clone();
        s.auth_url = if state == "login" {
            backend.auth_url.clone()
        } else {
            String::new()
        };
        s.error.clear();
    });
    // Before the route: the connection to the server which it starts says the name
    if state == "running" {
        crate::device_name::seen(&backend.self_dns);
    }
    tunnel.set_route(route);
    if state == "running" {
        // Not `backend.network`, which is the tailnet's display name, nor another node's name
        search_domain(tunnel, dns_suffix(&backend.self_dns));
    } else {
        forget_dns_suffix();
    }
    match state {
        "running" => POLL_RUNNING,
        "login" | "approval" => POLL_LOGIN,
        _ => POLL_STARTING,
    }
}

/// The tailnet's DNS suffix becomes a search domain of the tun device, so that `host` finds `host.<tailnet>`.
///
/// Linux: best effort, in the background; without the device (no tun) or without `resolvectl` it does nothing.
/// The core's own setting of the device (`~.`, the DNS) is kept.
#[cfg(target_os = "linux")]
fn search_domain(tunnel: &Tunnel, suffix: &str) {
    if tunnel.status().tun != "on" || !is_domain(suffix) {
        return;
    }
    let network = suffix.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let resolvectl = |args: &[&str]| {
            session_end::output(
                std::process::Command::new("resolvectl")
                    .args(args)
                    .stdin(Stdio::null()),
            )
            .ok()
            .filter(|o| o.status.success())
        };
        let Some(now) = resolvectl(&["domain", config::TUN_NAME]) else {
            return;
        };
        let Some(domains) = with_domain(&String::from_utf8_lossy(&now.stdout), &network) else {
            return;
        };
        let mut args = vec!["domain", config::TUN_NAME];
        args.extend(domains.iter().map(String::as_str));
        let _ = resolvectl(&args);
    });
}

#[cfg(not(windows))]
fn forget_dns_suffix() {}

/// Windows: the task that sets the suffix (the administrator's setup made it) runs once for each run of the core: the
/// tun device is made again with the core.
#[cfg(windows)]
fn search_domain(tunnel: &Tunnel, _suffix: &str) {
    if tunnel.inner.elevated.load(Ordering::Relaxed)
        && !DNS_SUFFIX_ASKED.swap(true, Ordering::SeqCst)
    {
        tauri::async_runtime::spawn_blocking(elevated::set_dns_suffix);
    }
}

#[cfg(windows)]
static DNS_SUFFIX_ASKED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
fn forget_dns_suffix() {
    DNS_SUFFIX_ASKED.store(false, Ordering::SeqCst);
}

#[cfg(not(any(windows, target_os = "linux")))]
fn search_domain(_: &Tunnel, _: &str) {}

/// A DNS name the tailnet could have (what `Network:` says; `-` before the login).
fn is_domain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

/// The device's domains (`resolvectl domain <device>` prints `Link 9 (pinohub): ~.`) with [network] added; None
/// when it is there already.
#[cfg(any(target_os = "linux", test))]
fn with_domain(printed: &str, network: &str) -> Option<Vec<String>> {
    let list = printed.split_once(':').map_or("", |(_, d)| d);
    let mut domains: Vec<String> = list.split_whitespace().map(str::to_owned).collect();
    if domains.iter().any(|d| d == network) {
        return None;
    }
    domains.push(network.to_owned());
    Some(domains)
}

/// What `sing-box api tailscale status` says of the endpoint.
#[derive(Debug, Default, PartialEq)]
struct Backend {
    /// Tailscale's backend state: `Running`, `NeedsLogin`, `NeedsMachineAuth`, `Starting`, ...
    state: String,
    network: String,
    auth_url: String,
    /// The other devices and this one's address, when running.
    peers: Vec<Peer>,
    self_ip: String,
    self_dns: String,
}

/// Another device of the tailnet (native.ts `Peer`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Peer {
    pub name: String,
    pub online: bool,
    /// `direct`, `derp`, ... (empty when there is no path).
    pub path: String,
    pub ip: String,
    /// The full name (`host.tail1234.ts.net`); empty when the list does not have it.
    pub dns: String,
    /// What the device runs, as Tailscale says it (`android`, `windows`, ...); empty when it is not known (yet).
    pub os: String,
}

/// `api tailscale peers`: `name<TAB>address<TAB>yes|no<TAB>path<TAB>...` for each other device.
fn parse_peers(text: &str) -> Vec<Peer> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split('\t');
            let name = f.next()?.trim();
            let ip = f.next()?.trim();
            let online = online_flag(f.next()?)?;
            let path = f.next()?.trim();
            if ip.parse::<std::net::IpAddr>().is_err() {
                return None;
            }
            Some(Peer {
                name: name.trim_end_matches(" (exit node)").to_owned(),
                online,
                path: if path == "-" { "" } else { path }.to_owned(),
                ip: ip.to_owned(),
                dns: String::new(),
                os: String::new(),
            })
        })
        .collect()
}

/// What the core said of a device's OS: the answer (empty when it has none), or how many times asking failed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OsAnswer {
    Is(String),
    Failed(u8),
}

/// A command that failed is asked again this many times (a core that has only just started may not answer yet).
const OS_TRIES: u8 = 5;

/// What each device runs, by its address: it does not change, so it is asked for once.
fn known_os() -> &'static Mutex<std::collections::HashMap<String, OsAnswer>> {
    static KNOWN: std::sync::OnceLock<Mutex<std::collections::HashMap<String, OsAnswer>>> =
        std::sync::OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

/// `OS:` in what `api tailscale peer show` prints (`-` for none), in lower case.
fn parse_os(text: &str) -> String {
    text.lines()
        .find_map(|line| line.trim().strip_prefix("OS:"))
        .map(|value| value.trim())
        .filter(|value| *value != "-")
        .unwrap_or_default()
        .to_lowercase()
}

/// Puts what each device runs in the list (`peer show` is asked for the devices that were not asked about yet).
async fn fill_os(core: &Path, api_port: u16, secret: &str, backend: &mut Backend) {
    let asked: Vec<(String, String)> = {
        let known = known_os().lock().unwrap();
        backend
            .peers
            .iter()
            .filter(|p| match known.get(&p.ip) {
                None => true,
                Some(OsAnswer::Is(_)) => false,
                Some(OsAnswer::Failed(times)) => *times < OS_TRIES,
            })
            .map(|p| {
                (
                    p.ip.clone(),
                    if p.dns.is_empty() {
                        p.name.clone()
                    } else {
                        p.dns.clone()
                    },
                )
            })
            .collect()
    };
    let answers = futures_util::future::join_all(asked.iter().map(|(_, name)| async move {
        api_text(core, api_port, secret, &["peer", "show", name.as_str()]).await
    }))
    .await;
    let mut known = known_os().lock().unwrap();
    for ((ip, _), answer) in asked.into_iter().zip(answers) {
        let next = match answer {
            Some(text) => OsAnswer::Is(parse_os(&text)),
            None => match known.get(&ip) {
                Some(OsAnswer::Failed(times)) => OsAnswer::Failed(times.saturating_add(1)),
                _ => OsAnswer::Failed(1),
            },
        };
        known.insert(ip, next);
    }
    for peer in &mut backend.peers {
        if let Some(OsAnswer::Is(os)) = known.get(&peer.ip) {
            peer.os = os.clone();
        }
    }
}

fn online_flag(value: &str) -> Option<bool> {
    match value.trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

fn dns_suffix(name: &str) -> &str {
    name.split_once('.')
        .filter(|(_, suffix)| suffix.contains('.') && is_domain(name))
        .map_or("", |(_, suffix)| suffix)
}

/// The pinned core's `peer list` puts self first (when present) and includes peers without path diagnostics.
/// Join the best-effort path data by IP, not by hostname, which is not unique.
fn merge_peer_list(list: &str, backend: &mut Backend) {
    let mut peers: std::collections::HashMap<_, _> = backend
        .peers
        .iter_mut()
        .map(|p| (p.ip.clone(), p))
        .collect();
    let mut missing = Vec::new();
    for (i, line) in list.lines().enumerate() {
        let mut fields = line.split('\t');
        let name = fields
            .next()
            .unwrap_or_default()
            .trim()
            .trim_end_matches('.');
        let ip = fields.next().unwrap_or_default().trim();
        let Some(online) = fields.next().and_then(online_flag) else {
            continue;
        };
        if ip.parse::<std::net::IpAddr>().is_err() {
            continue;
        }
        let dns = if dns_suffix(name).is_empty() {
            ""
        } else {
            name
        };
        if let Some(peer) = peers.get_mut(ip) {
            peer.dns = dns.to_owned();
        } else if i == 0 && online {
            backend.self_ip = ip.to_owned();
            backend.self_dns = dns.to_owned();
        } else {
            missing.push(Peer {
                name: name.split('.').next().unwrap_or_default().to_owned(),
                ip: ip.to_owned(),
                dns: dns.to_owned(),
                online,
                ..Peer::default()
            });
        }
    }
    backend.peers.extend(missing);
}

/// What the core prints for `api tailscale <args>`; None when it fails.
async fn api_text(core: &Path, api_port: u16, secret: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(core);
    cmd.args(["api", "tailscale"])
        .args(args)
        .env("BOX_API_URL", format!("127.0.0.1:{api_port}"))
        .env("BOX_API_SECRET", secret)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    no_window(&mut cmd);
    session_end::check().ok()?;
    match tokio::time::timeout(POLL_TIMEOUT, cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        _ => None,
    }
}

/// The two lists are independent: keep what either command could read, without delaying each other.
async fn ask_peers(core: &Path, api_port: u16, secret: &str, backend: &mut Backend) {
    let (paths, list) = tokio::join!(
        api_text(core, api_port, secret, &["peers"]),
        api_text(core, api_port, secret, &["peer", "list"]),
    );
    if let Some(text) = paths {
        backend.peers = parse_peers(&text);
    }
    if let Some(list) = list {
        merge_peer_list(&list, backend);
    }
    fill_os(core, api_port, secret, backend).await;
}

async fn ask(core: &Path, api_port: u16, secret: &str) -> Result<Backend, String> {
    let mut cmd = Command::new(core);
    cmd.args(["api", "tailscale", "status"])
        .env("BOX_API_URL", format!("127.0.0.1:{api_port}"))
        .env("BOX_API_SECRET", secret)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    no_window(&mut cmd);
    session_end::check().map_err(|e| e.to_string())?;
    let out = tokio::time::timeout(POLL_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "時間切れ".to_owned())?
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let mut backend = parse_status(&String::from_utf8_lossy(&out.stdout));
    if backend.state == "Running" {
        ask_peers(core, api_port, secret, &mut backend).await;
    }
    Ok(backend)
}

/// The lines are `  Label:   value` under the endpoint's tag (`-` for an empty value).
fn parse_status(text: &str) -> Backend {
    let mut backend = Backend::default();
    for line in text.lines() {
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let value = if value == "-" { "" } else { value };
        match label.trim() {
            "State" => backend.state = value.to_owned(),
            "Network" => backend.network = value.to_owned(),
            "Log in" => backend.auth_url = value.to_owned(),
            _ => {}
        }
    }
    backend
}

/// The screen's state and the route for what the core said. Once the traffic goes through the proxy it stays
/// there while the node only reconnects (`Starting`); it leaves when the user must act again.
fn classify(backend: &Backend, before: &Route, proxy_port: u16) -> (&'static str, Route) {
    match backend.state.as_str() {
        "Running" => ("running", Route::Proxy(proxy_port)),
        "NeedsLogin" => ("login", Route::Waiting(MSG_LOGIN.into())),
        "NeedsMachineAuth" => ("approval", Route::Waiting(MSG_APPROVAL.into())),
        _ => (
            "starting",
            match before {
                Route::Proxy(_) => before.clone(),
                _ => Route::Waiting(MSG_STARTING.into()),
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn only_a_denied_bind_means_a_reserved_port() {
        use std::io::{Error, ErrorKind};
        assert!(is_reserved(&Error::from(ErrorKind::PermissionDenied)));
        assert!(!is_reserved(&Error::from(ErrorKind::AddrInUse)));
        assert!(!is_reserved(&Error::from(ErrorKind::AddrNotAvailable)));
    }

    /// The tests that run a whole `Tunnel` set the environment (`PINOHUB_CORE`, `PINOHUB_CONFIG_DIR`): one at a time.
    #[cfg(target_os = "linux")]
    static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pinohub-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// The node stays the same only when the user's core and the administrator's setup are given the copied state.
    #[test]
    fn the_core_and_the_administrators_setup_are_given_the_state_among_the_secrets() {
        let dir = temp("state-test");
        let layout = data::layout_under(&dir);
        let app = layout.unified().expect("the unified folder is in use");
        let state = app.secrets_dir().join("tailscale-state");
        assert!(state.ends_with("pinohub/secrets/tailscale-state"));
        let paths = Paths::of(&layout);
        let o = Options::default();

        prepare(&paths, &o, 1, 2, "secret", false).unwrap();
        let config: Value = serde_json::from_slice(&std::fs::read(&paths.config).unwrap()).unwrap();
        assert_eq!(
            config["endpoints"][0]["state_directory"],
            state.to_string_lossy().as_ref()
        );

        let core = dir.join("core");
        std::fs::write(&core, "a core").unwrap();
        let elevated = elevated::Layout::new(&dir.join("ProgramData"));
        let script =
            setup_script_in(&o, r"PC\user", "S-1-5-21-1", &core, &elevated, &paths).unwrap();
        let line = format!(
            "$oldState = '{}'",
            state.to_string_lossy().replace('\'', "''")
        );
        assert!(script.contains(&line), "{script}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn what_was_written_by_hand_is_tidied_at_the_start_too() {
        let _env = ENV.lock().await;
        let dir = temp("tidy-test");
        std::env::set_var("PINOHUB_CONFIG_DIR", &dir);
        let by_hand = serde_json::json!({
            "hostname": " my-pc ",
            "authKey": "tskey-x\n",
            "controlUrl": "https://hs.example/",
        });
        store::set_section(SECTION, by_hand).unwrap();
        let o = Options::read();
        assert_eq!(
            (o.hostname.as_str(), o.auth_key.as_str()),
            ("my-pc", "tskey-x")
        );
        assert_eq!(o.control_url, "https://hs.example");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_status_lines_are_read() {
        let text = "ts\n  State:    NeedsLogin\n  Network:  -\n  Log in:   https://login.tailscale.com/a/abc123\n";
        assert_eq!(
            parse_status(text),
            Backend {
                state: "NeedsLogin".into(),
                network: String::new(),
                auth_url: "https://login.tailscale.com/a/abc123".into(),
                ..Default::default()
            }
        );
        let running = parse_status(
            "ts\n  State:    Running\n  Network:  example.ts.net\n  Auth:     auth key\n",
        );
        assert_eq!(running.state, "Running");
        assert_eq!(running.network, "example.ts.net");
        assert_eq!(running.auth_url, "");
    }

    #[test]
    fn a_node_that_reconnects_keeps_the_proxy_but_one_that_needs_the_user_does_not() {
        let starting = Backend {
            state: "Starting".into(),
            ..Default::default()
        };
        let proxy = Route::Proxy(7);
        assert_eq!(classify(&starting, &proxy, 7), ("starting", proxy.clone()));
        assert_eq!(
            classify(&starting, &Route::Direct, 7).1,
            Route::Waiting(MSG_STARTING.into())
        );
        let login = Backend {
            state: "NeedsLogin".into(),
            ..Default::default()
        };
        assert_eq!(
            classify(&login, &proxy, 7),
            ("login", Route::Waiting(MSG_LOGIN.into()))
        );
        let running = Backend {
            state: "Running".into(),
            ..Default::default()
        };
        assert_eq!(
            classify(&running, &Route::Direct, 9),
            ("running", Route::Proxy(9))
        );
    }

    #[test]
    fn the_options_are_cleaned_and_a_control_server_must_be_a_url() {
        let o = Options {
            hostname: "  my-pc ".into(),
            auth_key: " tskey-x\n".into(),
            control_url: " https://hs.example/ ".into(),
            ..Default::default()
        }
        .cleaned()
        .unwrap();
        assert_eq!(o.hostname, "my-pc");
        assert_eq!(o.auth_key, "tskey-x");
        assert_eq!(o.control_url, "https://hs.example");
        assert!(Options {
            control_url: "hs.example".into(),
            ..Default::default()
        }
        .cleaned()
        .is_err());
    }

    #[test]
    fn without_a_core_or_switched_off_the_os_network_is_used() {
        let on = Options::default();
        assert_eq!(initial_route(&on, false), Route::Direct);
        assert_eq!(
            initial_route(
                &Options {
                    enabled: false,
                    ..on.clone()
                },
                true
            ),
            Route::Direct
        );
        assert!(matches!(initial_route(&on, true), Route::Waiting(_)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_installed_linux_tun_session_uses_the_capability_binary() {
        let plain = Path::new("/usr/bin/pinohub-core");
        assert_eq!(session_core(plain, &Plan::Proxy), plain);
        assert_eq!(
            session_core(plain, &Plan::ChildTun),
            Path::new("/usr/lib/pinohub/pinohub-core")
        );
        let developer = Path::new("/tmp/fake-core");
        assert_eq!(session_core(developer, &Plan::ChildTun), developer);
    }

    /// The whole loop with a stand-in for the core (a script that answers like it): the route follows what the
    /// core says, and switching it off ends the process and goes back to the OS's network.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_route_follows_the_core_and_the_switch() {
        use std::os::unix::fs::PermissionsExt;
        let _env = ENV.lock().await;
        let dir = std::env::temp_dir().join(format!("pinohub-tunnel-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = dir.join("fake-core");
        std::fs::write(
            &core,
            "#!/bin/sh\ncase \"$1\" in\n run) echo \"$@\" > \"$0.args\"; exec sleep 600;;\n api) printf 'ts\\n  State:    Running\\n  Network:  fake.ts.net\\n';;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PINOHUB_CORE", &core);
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");
        // What an older version stored with the switch off
        store::set_section(SECTION, serde_json::json!({ "tun": false })).unwrap();

        let tunnel = Tunnel::start(|| {});
        let mut route = tunnel.route();
        assert!(matches!(*route.borrow(), Route::Waiting(_)));
        let wait = async {
            loop {
                if let Route::Proxy(port) = *route.borrow_and_update() {
                    return port;
                }
                route.changed().await.unwrap();
            }
        };
        let port = tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .expect("the route became the proxy");
        let status = tunnel.status();
        assert_eq!(
            (status.state, status.network.as_str()),
            ("running", "fake.ts.net")
        );
        let pid_file = dir.join("config/local/core.pid");
        let pid = tunnel.inner.pid.lock().unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&pid_file).unwrap(), pid.to_string());

        // The config the core got: the proxy's port, and no one else can read it (it holds the auth key)
        let config_path = dir.join("config/secrets/core.json");
        let config: Value = serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
        assert_eq!(config["inbounds"][0]["listen_port"], port);
        assert_eq!(config["inbounds"][1]["type"], "tun");
        assert_eq!(status.tun, "on");
        let mode = std::fs::metadata(&config_path)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
        let args = std::fs::read_to_string(dir.join("fake-core.args")).unwrap();
        assert!(args.starts_with("run -c "), "{args}");

        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        let off = async {
            while *route.borrow_and_update() != Route::Direct {
                route.changed().await.unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(5), off)
            .await
            .expect("the route went back to the OS's network");
        assert_eq!(tunnel.status().state, "off");
        assert!(!tunnel.options().enabled);
        assert!(!pid_file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An update that is about to replace the core's program ends the core, and the loop does not start it again. When
    /// Pinohub is still running after the wait, the update did not come: the core runs again.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_core_stays_down_for_an_update() {
        use std::os::unix::fs::PermissionsExt;
        let _env = ENV.lock().await;
        let dir = temp("update-test");
        std::fs::create_dir_all(&dir).unwrap();
        // Named as the core is, and with no `exec`: only a process of that name is ended
        let core = dir.join("pinohub-core");
        std::fs::write(
            &core,
            "#!/bin/sh\ncase \"$1\" in\n run) echo >> \"$0.starts\"; while :; do sleep 0.2; done;;\n api) printf 'ts\\n  State:    Running\\n';;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PINOHUB_CORE", &core);
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");
        let starts = || {
            std::fs::read_to_string(dir.join("pinohub-core.starts"))
                .map_or(0, |said| said.lines().count())
        };
        let started = |times: usize| async move {
            tokio::time::timeout(Duration::from_secs(15), async {
                while starts() < times {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("the core did not start {times} times"));
        };

        let tunnel = Tunnel::start(|| {});
        started(1).await;
        tunnel.stop_for_update(Duration::from_secs(6));
        assert!(tunnel.inner.pid.lock().unwrap().is_none());
        // Longer than the loop waits before it starts a core that ended again
        tokio::time::sleep(MIN_BACKOFF * 2).await;
        assert_eq!(starts(), 1, "the core started during the update");
        // The update did not come
        started(2).await;
        // (Switched off, so that this tunnel's loop goes idle and does not touch the next test's folders)
        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A core that cannot make the tun device ends at once: the proxy only follows, and the status says why.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_core_without_the_privilege_falls_back_to_the_proxy() {
        use std::os::unix::fs::PermissionsExt;
        let _env = ENV.lock().await;
        let dir = std::env::temp_dir().join(format!("pinohub-tun-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = dir.join("fake-core");
        // The config is the argument after `-c`; with a tun inbound the core says it is not permitted
        std::fs::write(
            &core,
            "#!/bin/sh\ncase \"$1\" in\n run) if grep -q '\"tun\"' \"$3\"; then echo 'configure tun interface: operation not permitted' >&2; exit 1; fi; exec sleep 600;;\n api) printf 'ts\\n  State:    Running\\n';;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PINOHUB_CORE", &core);
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");

        let tunnel = Tunnel::start(|| panic!("Linux never needs administrator approval"));
        let mut route = tunnel.route();
        let wait = async {
            loop {
                if let Route::Proxy(port) = *route.borrow_and_update() {
                    return port;
                }
                route.changed().await.unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .expect("the proxy came up without the tun device");
        let status = tunnel.status();
        assert_eq!(status.tun, "unavailable");
        assert_eq!(
            status.tun_note,
            "管理者権限がないため、他のアプリケーションは tailnet に接続できません"
        );
        assert_eq!(status.state, "running");
        // Asking again (the options saved) tries the device again
        assert!(tunnel.inner.tun_failed.lock().unwrap().is_some());
        // Waiting would not give the privilege: it is not tried again by itself
        assert!(tunnel
            .inner
            .tun_failed
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|f| f.retry_at.is_none()));
        // (Switched off, so that this tunnel's loop goes idle and does not touch the next test's folders)
        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        assert!(tunnel.inner.tun_failed.lock().unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The OS's Tailscale is running: the core is not started (it would take the same addresses and the DNS), and
    /// the traffic goes through the OS's network; the core starts by itself when the OS's Tailscale stops, and ends
    /// when it starts.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_core_waits_while_the_os_tailscale_runs() {
        use std::os::unix::fs::PermissionsExt;
        let _env = ENV.lock().await;
        let dir =
            std::env::temp_dir().join(format!("pinohub-conflict-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = dir.join("fake-core");
        std::fs::write(
            &core,
            "#!/bin/sh\ncase \"$1\" in\n run) if grep -q '\"tun\"' \"$3\"; then echo 'configure tun interface: operation not permitted' >&2; exit 1; fi; exec sleep 600;;\n api) printf 'ts\\n  State:    Running\\n';;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PINOHUB_CORE", &core);
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "1");
        store::set_section(SECTION, serde_json::to_value(Options::default()).unwrap()).unwrap();

        let tunnel = Tunnel::start(|| {});
        let until = |what: &'static str, ok: Box<dyn Fn(&Tunnel) -> bool>| {
            let tunnel = tunnel.clone();
            async move {
                tokio::time::timeout(Duration::from_secs(20), async {
                    while !ok(&tunnel) {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                })
                .await
                .unwrap_or_else(|_| panic!("{what}"));
            }
        };
        // The OS's Tailscale is there from the start: no core, the OS's network
        until(
            "conflict at start",
            Box::new(|t| t.status().state == "conflict"),
        )
        .await;
        assert!(matches!(*tunnel.route().borrow(), Route::Direct));
        assert!(tunnel.inner.pid.lock().unwrap().is_none());
        // It stops: the core starts by itself
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");
        until(
            "the core after the OS's Tailscale stopped",
            Box::new(|t| matches!(*t.route().borrow(), Route::Proxy(_))),
        )
        .await;
        // It starts again: the core ends
        std::env::set_var("PINOHUB_OS_TAILSCALE", "1");
        until(
            "conflict again",
            Box::new(|t| t.status().state == "conflict"),
        )
        .await;
        assert!(matches!(*tunnel.route().borrow(), Route::Direct));
        assert!(tunnel.inner.pid.lock().unwrap().is_none());
        // (Switched off, so that this tunnel's loop goes idle and does not touch the next test's folders)
        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        std::env::remove_var("PINOHUB_OS_TAILSCALE");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_device_runs_is_read_from_its_details() {
        let shown = "DNS name:       pixei9.t.ts.net\nHost name:      pixei9\nOS:             Android\nIPs:            100.90.0.173\n";
        assert_eq!(parse_os(shown), "android");
        assert_eq!(parse_os("Host name: x\nOS:             -\n"), "");
        assert_eq!(parse_os("nothing"), "");
    }

    #[test]
    fn the_devices_and_this_ones_address_are_read() {
        let peers = "pixei9\t100.90.0.173\tyes\tderp\ttok\t1m ago\t284 B\t3 KB\n\
            old\t100.70.0.3\tno\t-\ttok\tnever\t0 B\t0 B\n";
        let p = parse_peers(peers);
        assert_eq!(p.len(), 2);
        assert_eq!(
            p[0],
            Peer {
                name: "pixei9".into(),
                online: true,
                path: "derp".into(),
                ip: "100.90.0.173".into(),
                dns: String::new(),
                os: String::new(),
            }
        );
        assert!(!p[1].online && p[1].path.is_empty());
        assert!(parse_peers("").is_empty() && parse_peers("junk\n").is_empty());
        let list = "me.t.ts.net\t100.107.1.255\tyes\n\
            pixei9.t.ts.net\t100.90.0.173\tyes\n\
            old.t.ts.net\t100.70.0.3\tno\n";
        let mut backend = Backend {
            peers: p,
            ..Backend::default()
        };
        merge_peer_list(list, &mut backend);
        assert_eq!(backend.self_ip, "100.107.1.255");
        assert_eq!(backend.self_dns, "me.t.ts.net");
        assert_eq!(backend.peers[0].dns, "pixei9.t.ts.net");
        assert_eq!(backend.peers[0].path, "derp");
        // `peer list` still provides the addresses and names when path diagnostics cannot be read.
        let mut backend = Backend::default();
        merge_peer_list(list, &mut backend);
        assert_eq!(backend.self_ip, "100.107.1.255");
        assert_eq!(backend.peers.len(), 2);
        assert_eq!(backend.peers[0].name, "pixei9");
    }

    #[test]
    fn shared_peers_do_not_override_the_local_dns_suffix() {
        let list = "me.tail1.ts.net.\t100.1.1.1\tyes\n\
            a.other.ts.net\t100.1.1.2\tyes\n\
            b.other.ts.net\t100.1.1.3\tyes\n";
        let mut backend = Backend::default();
        merge_peer_list(list, &mut backend);
        assert_eq!(dns_suffix(&backend.self_dns), "tail1.ts.net");
        assert_eq!(dns_suffix("missing"), "");
        assert_eq!(dns_suffix("a.b c.d"), "");
    }

    #[test]
    fn the_tailnet_becomes_a_search_domain_once() {
        assert!(is_domain("tail695e9a.ts.net"));
        assert!(!is_domain("-") && !is_domain("") && !is_domain("a b") && !is_domain("-x.net"));
        let printed = "Link 9 (pinohub): ~.\n";
        assert_eq!(
            with_domain(printed, "t.ts.net"),
            Some(vec!["~.".to_string(), "t.ts.net".to_string()])
        );
        assert_eq!(
            with_domain("Link 9 (pinohub): ~. t.ts.net\n", "t.ts.net"),
            None
        );
        // Nothing printed yet: only the tailnet
        assert_eq!(
            with_domain("Link 9 (pinohub):\n", "t.ts.net"),
            Some(vec!["t.ts.net".to_string()])
        );
    }

    #[test]
    fn the_options_have_the_screen_s_names() {
        let v = serde_json::to_value(Options::default()).unwrap();
        assert_eq!(v["authKey"], "");
        assert_eq!(v["controlUrl"], "");
        // A file without the section, or with part of it, reads as the defaults
        let part: Options = serde_json::from_str(r#"{"hostname":"x"}"#).unwrap();
        assert!(part.enabled);
        assert_eq!(part.hostname, "x");
        // There are no switches any more: what an older version stored is ignored, and not written again
        let old: Options = serde_json::from_str(r#"{"enabled":false,"tun":false}"#).unwrap();
        assert_eq!(old, Options::default());
        let written = serde_json::to_value(&old).unwrap();
        assert!(written.get("enabled").is_none() && written.get("tun").is_none());
    }

    #[test]
    fn why_the_other_applications_cannot_connect_is_one_sentence() {
        #[cfg(target_os = "linux")]
        for why in [
            "tailnet の接続を起動できません（Permission denied (os error 13)）",
            "終了コード 1: configure tun interface: operation not permitted",
        ] {
            assert_eq!(
                unavailable_note(why),
                "管理者権限がないため、他のアプリケーションは tailnet に接続できません"
            );
        }
        // Anything else: the same sentence without the core's own words, and it is tried again later
        assert_eq!(
            unavailable_note("no such device"),
            "他のアプリケーションは tailnet に接続できません"
        );
        assert!(TunFailure::new("no such device".into()).retry_at.is_some());
        #[cfg(target_os = "linux")]
        assert!(TunFailure::new("operation not permitted".into())
            .retry_at
            .is_none());
    }

    /// A tun device that cannot be made for a passing reason is given up for a while, then tried again: the whole
    /// loop (`run`, `decide`) with a stand-in whose first run with the device fails.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_tun_device_that_failed_once_is_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        let _env = ENV.lock().await;
        let dir = std::env::temp_dir().join(format!("pinohub-retry-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = dir.join("fake-core");
        std::fs::write(
            &core,
            "#!/bin/sh\ncase \"$1\" in\n run) if grep -q '\"tun\"' \"$3\" && [ ! -e \"$0.once\" ]; then : > \"$0.once\"; echo 'device or resource busy' >&2; exit 1; fi; exec sleep 600;;\n api) printf 'ts\\n  State:    Running\\n';;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PINOHUB_CORE", &core);
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");

        let tunnel = Tunnel::start(|| {});
        for want in ["unavailable", "on"] {
            tokio::time::timeout(Duration::from_secs(20), async {
                while !(tunnel.status().tun == want && tunnel.status().state == "running") {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{want}: {:?}", tunnel.status()));
        }
        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tried again and failing again: the status says `unavailable` all along, so the screen's row stays.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_tun_device_tried_again_stays_unavailable_until_the_core_is_up_with_it() {
        use std::os::unix::fs::PermissionsExt;
        let _env = ENV.lock().await;
        let dir = std::env::temp_dir().join(format!("pinohub-again-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let core = dir.join("fake-core");
        // With the device it fails a moment after its start (the retry lasts long enough to be seen)
        std::fs::write(
            &core,
            "#!/bin/sh\ncase \"$1\" in\n run) if grep -q '\"tun\"' \"$3\"; then echo x >> \"$0.tries\"; sleep 0.3; echo 'device or resource busy' >&2; exit 1; fi; exec sleep 600;;\n api) printf 'ts\\n  State:    Running\\n';;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PINOHUB_CORE", &core);
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");
        let tries = || {
            std::fs::read_to_string(dir.join("fake-core.tries")).map_or(0, |t| t.lines().count())
        };

        let tunnel = Tunnel::start(|| {});
        tokio::time::timeout(Duration::from_secs(20), async {
            while tunnel.status().tun != "unavailable" {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("given up");
        // Until the second retry has begun, so the first one is over
        tokio::time::timeout(Duration::from_secs(30), async {
            while tries() < 3 {
                let status = tunnel.status();
                assert_eq!(status.tun, "unavailable", "{status:?}");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("tried again");
        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_administrator_rights_are_notified_once_for_each_thing_to_approve() {
        #[cfg(target_os = "linux")]
        let _env = ENV.lock().await;
        let dir = std::env::temp_dir().join(format!("pinohub-notice-test-{}", std::process::id()));
        std::env::set_var("PINOHUB_CONFIG_DIR", &dir);
        assert!(first_notice("a"));
        assert!(!first_notice("a"));
        assert!(first_notice("b"));
        assert!(needs_approval("setup") && needs_approval("outdated"));
        assert!(!needs_approval("on") && !needs_approval("unavailable") && !needs_approval("off"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The administrator's part on a real Windows, without the UAC question: an elevated CI runner only (it registers
    /// tasks and writes `%ProgramData%\Pinohub`). `PINOHUB_CORE` is the real core.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "changes the machine: run by CI"]
    async fn privileged_windows_keeps_the_old_elevated_core_until_approved() {
        let real = core_path().expect("PINOHUB_CORE");
        let dir = std::env::temp_dir().join(format!("pinohub-admin-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");
        let layout = elevated::Layout::current().unwrap();
        assert!(elevated::administrator());

        // The approval, then the app with the same core
        setup(&Options::default()).unwrap();
        let first = elevated::installed(&layout).unwrap();
        let tunnel = Tunnel::start(|| {});
        wait_for_tun(&tunnel, "on").await;
        let adapter = elevated_powershell("(Get-NetAdapter -Name 'pinohub').Status");
        assert!(adapter.contains("Up"), "{adapter}");

        // An update: another core in the app's folder (bytes after an .exe do not change what it does)
        let newer = dir.join("pinohub-core.exe");
        let mut bytes = std::fs::read(&real).unwrap();
        bytes.push(0);
        std::fs::write(&newer, bytes).unwrap();
        std::env::set_var("PINOHUB_CORE", &newer);
        tunnel.kick();
        wait_for_tun(&tunnel, "outdated").await;
        assert_eq!(elevated::installed(&layout).unwrap(), first);

        // Approved: the new core replaces the old one while Pinohub runs
        setup(&Options::default()).unwrap();
        tunnel.kick();
        wait_for_tun(&tunnel, "on").await;
        assert_eq!(
            elevated::file_hash(&layout.exe).unwrap(),
            elevated::file_hash(&newer).unwrap()
        );
        // Stop the loop before the uninstall
        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        wait_for_tun(&tunnel, "off").await;

        uninstall();
        assert!(!layout.dir.exists());
        assert_eq!(
            elevated_powershell(&elevated::state_script()).trim(),
            "Missing"
        );
        std::env::set_var("PINOHUB_CORE", &real);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    fn end_test(tunnel: &Tunnel) {
        tunnel
            .set_options(Options {
                enabled: false,
                ..Default::default()
            })
            .unwrap();
        std::thread::sleep(Duration::from_secs(3));
    }

    /// The app's loop on a real Windows with what goes wrong: the task deleted, a port held by another program, the
    /// setup of another user. Each goes through `run` and `decide`.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "changes the machine: run by CI"]
    async fn privileged_windows_falls_back_to_the_proxy_when_the_task_cannot_run() {
        core_path().expect("PINOHUB_CORE");
        let dir =
            std::env::temp_dir().join(format!("pinohub-fallback-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        std::env::set_var("PINOHUB_OS_TAILSCALE", "0");
        let layout = elevated::Layout::current().unwrap();
        setup(&Options::default()).unwrap();
        let tunnel = Tunnel::start(|| {});
        wait_for_tun(&tunnel, "on").await;

        // The task is deleted: the proxy, and the button that makes it again
        elevated::stop();
        elevated_powershell("Unregister-ScheduledTask -TaskName 'Pinohub Core' -Confirm:$false");
        tunnel.kick();
        wait_for_tun(&tunnel, "setup").await;
        setup(&Options::default()).unwrap();
        tunnel.kick();
        wait_for_tun(&tunnel, "on").await;

        // Another program holds the core's port: new ports by the approval
        let port = elevated::installed(&layout).unwrap().proxy_port;
        elevated::stop();
        let held = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        tunnel.kick();
        wait_for_tun(&tunnel, "setup").await;
        drop(held);
        setup(&Options::default()).unwrap();
        tunnel.kick();
        wait_for_tun(&tunnel, "on").await;

        // A setup this user may not read is another's: the reason, and nothing to approve
        let user = elevated::identity().unwrap().0;
        let file = layout.setup.display().to_string();
        elevated_powershell(&format!("icacls.exe '{file}' /deny '{user}:(RD)'"));
        tunnel.kick();
        wait_for_tun(&tunnel, "unavailable").await;
        assert!(tunnel.status().tun_note.starts_with("別のユーザー"));
        elevated_powershell(&format!("icacls.exe '{file}' /remove:d '{user}'"));

        end_test(&tunnel);
        uninstall();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A newer core whose setup fails, early or half way, leaves the old elevated core as it was.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "changes the machine: run by CI"]
    async fn privileged_windows_a_failed_setup_keeps_the_old_core() {
        let real = core_path().expect("PINOHUB_CORE");
        let dir = std::env::temp_dir().join(format!("pinohub-failed-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        let layout = elevated::Layout::current().unwrap();
        setup(&Options::default()).unwrap();
        let first = elevated::installed(&layout).unwrap();
        let old = elevated::file_hash(&layout.exe).unwrap();
        let newer = dir.join("pinohub-core.exe");
        let mut bytes = std::fs::read(&real).unwrap();
        bytes.push(0);
        std::fs::write(&newer, &bytes).unwrap();
        std::env::set_var("PINOHUB_CORE", &newer);
        let (user, sid) = elevated::identity().unwrap();

        // The file is swapped while the administrator rights are asked
        let script = setup_script(&Options::default(), &user, &sid).unwrap();
        bytes.push(0);
        std::fs::write(&newer, &bytes).unwrap();
        let error = elevated::run_elevated(&script).unwrap_err();
        assert!(error.contains("changed"), "{error}");
        // A failure after the core was replaced: the tasks cannot be registered for a user there is not
        let script = setup_script(&Options::default(), r"NOSUCH\nobody", &sid).unwrap();
        elevated::run_elevated(&script).unwrap_err();

        assert_eq!(elevated::file_hash(&layout.exe).unwrap(), old);
        assert_eq!(elevated::installed(&layout).unwrap(), first);
        assert!(!layout.dir.join("pinohub-core.new.exe").exists());
        elevated::start().unwrap();
        let mut answered = false;
        for _ in 0..60 {
            if ask(&real, first.api_port, &first.secret).await.is_ok() {
                answered = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        elevated::stop();
        uninstall();
        std::env::set_var("PINOHUB_CORE", &real);
        assert!(answered, "the old core does not run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The extra monitor's folder is there first, with the permissions `%ProgramData%` gives (every user may write),
    /// as older versions left it: the tailnet's approval still works, and the monitor's works too.
    #[cfg(windows)]
    #[test]
    #[ignore = "changes the machine: run by CI"]
    fn privileged_windows_with_the_display_folder_there_first() {
        core_path().expect("PINOHUB_CORE");
        let dir = std::env::temp_dir().join(format!("pinohub-display-test-{}", std::process::id()));
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        let layout = elevated::Layout::current().unwrap();
        let parent = layout.dir.parent().unwrap().to_owned();
        let display = parent.join("display");
        elevated_powershell(&format!(
            "Remove-Item -LiteralPath '{}' -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory -Path '{}' -Force | Out-Null",
            parent.display(),
            display.display()
        ));
        setup(&Options::default()).unwrap();
        assert!(elevated::installed(&layout).is_some());
        // Only reading is left to the users
        let access = elevated_powershell(&format!(
            "(Get-Acl -LiteralPath '{}').Access | Where-Object {{ $_.IdentityReference.Value -eq 'BUILTIN\\Users' }} | ForEach-Object {{ $_.FileSystemRights.ToString() }}",
            parent.display()
        ));
        assert_eq!(access.trim(), "ReadAndExecute, Synchronize");

        // The monitor's approval with its own folder there, and again
        for _ in 0..2 {
            crate::display::vdd::install().unwrap();
        }
        assert!(display.join("device.ps1").is_file());
        let left: Vec<_> = std::fs::read_dir(&parent)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("vdd-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        uninstall();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The uninstaller's own command (NSIS writes `$` as `$$`).
    #[cfg(windows)]
    fn uninstall() {
        let hooks = include_str!("../../windows/hooks.nsh");
        let command = hooks
            .split_once("-Command $\\\"")
            .and_then(|(_, rest)| rest.split_once("$\\\"\" SW_HIDE"))
            .expect("the uninstall command")
            .0
            .replace("$$", "$");
        elevated_powershell(&command);
    }

    /// `cmd.exe` runs the user's `AutoRun` value unless it is started with `/d`: a program of the user's could then run
    /// anything with the privilege of the task that the user may start.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "changes the machine: run by CI"]
    async fn privileged_windows_task_does_not_run_the_users_autorun() {
        core_path().expect("PINOHUB_CORE");
        let dir = std::env::temp_dir().join(format!("pinohub-autorun-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("PINOHUB_CONFIG_DIR", dir.join("config"));
        let marker = dir.join("autorun.txt");
        let layout = elevated::Layout::current().unwrap();
        setup(&Options::default()).unwrap();
        let installed = elevated::installed(&layout).unwrap();
        let key = r"'HKCU:\Software\Microsoft\Command Processor'";
        elevated_powershell(&format!(
            "if (-not (Test-Path {key})) {{ New-Item -Path {key} -Force | Out-Null }}; Set-ItemProperty -Path {key} -Name AutoRun -Value 'whoami /groups >> \"{}\"'",
            marker.display()
        ));
        let started = elevated::start();
        let core = core_path().unwrap();
        let mut answered = false;
        for _ in 0..60 {
            if ask(&core, installed.api_port, &installed.secret)
                .await
                .is_ok()
            {
                answered = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        elevated::stop();
        elevated_powershell(&format!("Remove-ItemProperty -Path {key} -Name AutoRun"));
        let said = std::fs::read_to_string(&marker).unwrap_or_default();
        uninstall();
        assert!(
            started.is_ok() && answered,
            "the core did not run: {started:?}"
        );
        assert!(
            !marker.exists(),
            "AutoRun ran with the task (high integrity: {}):\n{said}",
            said.contains("S-1-16-12288")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    async fn wait_for_tun(tunnel: &Tunnel, tun: &str) {
        let wait = async {
            loop {
                let s = tunnel.status();
                // `login`: the core answers over its API (nobody signs in here)
                if s.tun == tun && (tun == "off" || s.state == "login") {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(90), wait)
            .await
            .unwrap_or_else(|_| panic!("{tun}: {:?}", tunnel.status()));
    }

    #[cfg(windows)]
    fn elevated_powershell(script: &str) -> String {
        let out = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-EncodedCommand",
                &elevated::encode_command(script),
            ])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}
