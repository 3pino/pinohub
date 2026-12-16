//! The tailnet on a PC (Linux and Windows): pinohub runs the core (sing-box with the tailscale endpoint, the same as
//! Android's, built by core/build.sh) as a child process while it lives, in the tray included. The PC needs no
//! Tailscale of its own: the core is the tailnet node (docs/tunnel.md, "PC").
//!
//! It is a local proxy only: SOCKS5/HTTP on `127.0.0.1:<port>`, no tun, so it needs no privilege. pinohub's own
//! connection to the server goes through it (`server/link.rs`, by [`Route`]); another app of 3pino reaches the
//! tailnet through it too (the address is in what pinohub hands them, `server/handoff.rs`).
//!
//! The state comes from the core's own command `sing-box api tailscale status`, asked of the `api` service the
//! config has on a local port (the secret and the ports are made at each start).
//!
//! When the core is not there (a development build without `scripts/fetch-core.sh --desktop`) or switched off, the
//! route is [`Route::Direct`]: the OS's own network, so an OS's Tailscale still works as before.

mod config;

use crate::apps::store;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::State;
use tokio::process::Command;
use tokio::sync::watch;

const MIN_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// A run this long was a good one: the next failure starts the waiting over.
const GOOD_RUN: Duration = Duration::from_secs(60);
/// How often the state is asked: quickly while the node is coming up or needs the user, slowly while it runs.
const POLL_STARTING: Duration = Duration::from_secs(1);
const POLL_LOGIN: Duration = Duration::from_secs(2);
const POLL_RUNNING: Duration = Duration::from_secs(30);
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
    /// Use the core. A PC with the OS's Tailscale can switch it off (the OS's network is used then).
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
    fn read() -> Self {
        store::section(SECTION)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    fn cleaned(mut self) -> Result<Self, String> {
        self.hostname = self.hostname.trim().to_owned();
        self.auth_key = self.auth_key.trim().to_owned();
        self.control_url = self.control_url.trim().trim_end_matches('/').to_owned();
        let is_url =
            self.control_url.starts_with("https://") || self.control_url.starts_with("http://");
        if !self.control_url.is_empty() && !is_url {
            return Err(
                "コントロールサーバーのアドレスは http:// か https:// で始めてください".into(),
            );
        }
        Ok(self)
    }

    fn node_name(&self) -> String {
        if self.hostname.is_empty() {
            config::default_hostname(&crate::server::device_name())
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
    /// `approval` (the tailnet's admin must approve), `running`, `error` (the core stopped; it is started again).
    pub state: &'static str,
    /// The node's name on the tailnet.
    pub hostname: String,
    /// The tailnet's name, once known.
    pub network: String,
    /// Where to sign in (state `login`).
    pub auth_url: String,
    /// Why the core stopped (state `error`).
    pub error: String,
}

/// The core and what is known of it (cheap to clone).
#[derive(Clone)]
pub struct Tunnel {
    inner: Arc<Inner>,
}

struct Inner {
    status: Mutex<TunnelStatus>,
    options: watch::Sender<Options>,
    route: watch::Sender<Route>,
    /// The running core's process ID, to end it when pinohub exits.
    pid: Mutex<Option<u32>>,
}

impl Tunnel {
    pub fn start() -> Self {
        let options = Options::read();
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
                options: options_tx,
                route: watch::channel(route).0,
                pid: Mutex::new(None),
            }),
        };
        tauri::async_runtime::spawn(run(tunnel.clone(), options_rx));
        tunnel
    }

    pub fn status(&self) -> TunnelStatus {
        self.inner
            .status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// How the server is reached now, and when that changes.
    pub fn route(&self) -> watch::Receiver<Route> {
        self.inner.route.subscribe()
    }

    pub fn options(&self) -> Options {
        self.inner.options.borrow().clone()
    }

    fn set_options(&self, options: Options) -> Result<(), String> {
        let options = options.cleaned()?;
        let value = serde_json::to_value(&options).map_err(|e| e.to_string())?;
        store::set_section(SECTION, value)?;
        self.inner.options.send_if_modified(|current| {
            let changed = *current != options;
            *current = options;
            changed
        });
        Ok(())
    }

    /// Ends the core now (pinohub is exiting; the child would not outlive it for long, but not on its own).
    pub fn stop_now(&self) {
        let pid = self.inner.pid.lock().ok().and_then(|mut p| p.take());
        if let Some(pid) = pid {
            kill_process(pid);
        }
    }

    fn set_status(&self, change: impl FnOnce(&mut TunnelStatus)) {
        if let Ok(mut s) = self.inner.status.lock() {
            change(&mut s);
        }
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

fn initial_route(options: &Options, core: bool) -> Route {
    if options.enabled && core {
        Route::Waiting(MSG_STARTING.into())
    } else {
        Route::Direct
    }
}

const MSG_STARTING: &str = "tailnet に接続しています";
const MSG_LOGIN: &str = "tailnet にログインしてください（ホームの「ログイン」）";
const MSG_APPROVAL: &str = "tailnet の管理者の承認を待っています";
const MSG_RESTART: &str = "tailnet のコアが止まりました。起動し直します";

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

// ---------------------------------------------------------------------------------------------- the process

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

/// The core's files: `<config dir>/tunnel/` (the config with the auth key in it, the logs, the node's state).
struct Paths {
    dir: PathBuf,
    config: PathBuf,
    log: PathBuf,
    prev_log: PathBuf,
    stderr: PathBuf,
    pid: PathBuf,
    state: PathBuf,
}

impl Paths {
    fn new() -> Result<Self, String> {
        let dir = store::config_dir()
            .ok_or("設定のフォルダーがありません")?
            .join("tunnel");
        Ok(Self {
            config: dir.join("config.json"),
            log: dir.join("core.log"),
            prev_log: dir.join("core.prev.log"),
            stderr: dir.join("core.stderr.log"),
            pid: dir.join("core.pid"),
            state: dir.join("tailscale"),
            dir,
        })
    }
}

fn free_ports() -> std::io::Result<(u16, u16)> {
    let a = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let b = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok((a.local_addr()?.port(), b.local_addr()?.port()))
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
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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
    let Some(pid) = std::fs::read_to_string(pid_file)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
    else {
        return;
    };
    let _ = std::fs::remove_file(pid_file);
    kill_process(pid);
}

/// Ends the core's process `pid`, only if it is the core (the ID may have gone to another program since).
fn kill_process(pid: u32) {
    #[cfg(target_os = "linux")]
    {
        let is_core = std::fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .is_some_and(|n| n.starts_with("pinohub-core"));
        if is_core {
            let _ = std::process::Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args([
                "/PID",
                &pid.to_string(),
                "/FI",
                "IMAGENAME eq pinohub-core.exe",
                "/F",
            ])
            .creation_flags(0x0800_0000)
            .status();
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

/// The last line of a log (what the core said when it stopped).
fn last_line(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(4096)..]).into_owned();
    let line = text.lines().rev().find(|l| !l.trim().is_empty())?;
    Some(line.trim().chars().take(240).collect())
}

// ---------------------------------------------------------------------------------------------- the loop

async fn run(tunnel: Tunnel, mut options: watch::Receiver<Options>) {
    let mut backoff = MIN_BACKOFF;
    loop {
        let o = options.borrow_and_update().clone();
        let node = o.node_name();
        let core = match (o.enabled, core_path()) {
            (true, Some(core)) => core,
            (enabled, _) => {
                tunnel.set_status(|s| {
                    *s = TunnelStatus {
                        enabled,
                        state: if enabled { "missing" } else { "off" },
                        hostname: node,
                        ..Default::default()
                    }
                });
                tunnel.set_route(Route::Direct);
                if options.changed().await.is_err() {
                    return;
                }
                continue;
            }
        };
        tunnel.set_status(|s| {
            *s = TunnelStatus {
                enabled: true,
                state: "starting",
                hostname: node,
                ..Default::default()
            }
        });
        tunnel.set_route(Route::Waiting(MSG_STARTING.into()));
        let started = Instant::now();
        let why = tokio::select! {
            why = session(&tunnel, &core, &o) => why,
            changed = options.changed() => {
                // The core is ended with the dropped session
                if changed.is_err() {
                    return;
                }
                backoff = MIN_BACKOFF;
                continue;
            }
        };
        tunnel.stop_now();
        eprintln!("pinohub: the tailnet core stopped: {why}");
        tunnel.set_status(|s| {
            s.state = "error";
            s.error = why;
            s.auth_url.clear();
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

/// One run of the core, until it ends; returns why.
async fn session(tunnel: &Tunnel, core: &Path, o: &Options) -> String {
    let paths = match Paths::new() {
        Ok(p) => p,
        Err(e) => return e,
    };
    let (proxy_port, api_port) = match free_ports() {
        Ok(p) => p,
        Err(e) => return format!("ポートを確保できません（{e}）"),
    };
    let secret = secret();
    if let Err(e) = prepare(&paths, o, proxy_port, api_port, &secret) {
        return format!("コアの設定を書けません（{e}）");
    }
    let stderr = match std::fs::File::create(&paths.stderr) {
        Ok(f) => Stdio::from(f),
        Err(_) => Stdio::null(),
    };
    let mut cmd = Command::new(core);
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
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return format!("コアを起動できません（{e}）"),
    };
    if let Some(pid) = child.id() {
        if let Ok(mut p) = tunnel.inner.pid.lock() {
            *p = Some(pid);
        }
        let _ = std::fs::write(&paths.pid, pid.to_string());
    }
    eprintln!("pinohub: the tailnet core runs (proxy 127.0.0.1:{proxy_port})");

    let mut wait = POLL_STARTING;
    loop {
        tokio::select! {
            exit = child.wait() => {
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
                wait = apply(tunnel, backend, proxy_port);
            }
        }
    }
}

/// Makes the folder and the config, and moves the last run's log aside.
fn prepare(
    paths: &Paths,
    o: &Options,
    proxy_port: u16,
    api_port: u16,
    secret: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(&paths.state).map_err(|e| e.to_string())?;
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
    });
    let body = serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?;
    write_private(&paths.config, &body).map_err(|e| e.to_string())
}

/// Takes what the core said of the tailnet; returns how long to wait before asking again.
fn apply(tunnel: &Tunnel, backend: Result<Backend, String>, proxy_port: u16) -> Duration {
    // Not answering (the core is still starting) is not a state: what is known stays
    let Ok(backend) = backend else {
        return POLL_STARTING;
    };
    let before = tunnel.inner.route.borrow().clone();
    let (state, route) = classify(&backend, &before, proxy_port);
    tunnel.set_status(|s| {
        s.state = state;
        s.network = backend.network.clone();
        s.auth_url = if state == "login" {
            backend.auth_url.clone()
        } else {
            String::new()
        };
        s.error.clear();
    });
    tunnel.set_route(route);
    match state {
        "running" => POLL_RUNNING,
        "login" | "approval" => POLL_LOGIN,
        _ => POLL_STARTING,
    }
}

// ---------------------------------------------------------------------------------------------- the core's answer

/// What `sing-box api tailscale status` says of the endpoint.
#[derive(Debug, Default, PartialEq)]
struct Backend {
    /// Tailscale's backend state: `Running`, `NeedsLogin`, `NeedsMachineAuth`, `Starting`, ...
    state: String,
    network: String,
    auth_url: String,
}

async fn ask(core: &Path, api_port: u16, secret: &str) -> Result<Backend, String> {
    let mut cmd = Command::new(core);
    cmd.args(["api", "tailscale", "status"])
        .env("BOX_API_URL", format!("127.0.0.1:{api_port}"))
        .env("BOX_API_SECRET", secret)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    no_window(&mut cmd);
    let out = tokio::time::timeout(POLL_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "時間切れ".to_owned())?
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(parse_status(&String::from_utf8_lossy(&out.stdout)))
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
    fn the_status_lines_are_read() {
        let text = "ts\n  State:    NeedsLogin\n  Network:  -\n  Log in:   https://login.tailscale.com/a/abc123\n";
        assert_eq!(
            parse_status(text),
            Backend {
                state: "NeedsLogin".into(),
                network: String::new(),
                auth_url: "https://login.tailscale.com/a/abc123".into(),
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

    /// The whole loop with a stand-in for the core (a script that answers like it): the route follows what the
    /// core says, and switching it off ends the process and goes back to the OS's network.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_route_follows_the_core_and_the_switch() {
        use std::os::unix::fs::PermissionsExt;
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

        let tunnel = Tunnel::start();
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

        // The config the core got: the proxy's port, and no one else can read it (it holds the auth key)
        let config_path = dir.join("config/tunnel/config.json");
        let config: Value = serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
        assert_eq!(config["inbounds"][0]["listen_port"], port);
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
        let _ = std::fs::remove_dir_all(&dir);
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
    }
}
