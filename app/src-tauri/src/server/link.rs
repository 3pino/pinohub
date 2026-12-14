//! The one WebSocket to the server. Connects again by itself, waiting longer after each failure (up to
//! a minute), and at once when the address changes.

use super::handoff::Handoff;
use super::messages::{is_synced_text, notice};
use super::protocol::{self, Incoming};
use super::ServerStatus;
use crate::apps::store;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::{self, Message};

const MIN_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The server pings every minute; nothing for this long: the connection is gone.
const SILENCE: Duration = Duration::from_secs(150);
const PING_EVERY: Duration = Duration::from_secs(45);
const CLOSED: &str = "サーバーが接続を閉じました";

/// The event the screen hears when a clip came or went (`{ type, id }`), to read the history again.
pub const CLIPS_EVENT: &str = "pinohub://clips";

/// The connection and the HTTP client, shared by the commands (cheap to clone).
#[derive(Clone)]
pub struct ServerLink {
    inner: Arc<Inner>,
}

struct Inner {
    status: Mutex<ServerStatus>,
    url: watch::Sender<String>,
    device: String,
    http: reqwest::Client,
    /// The running apps on this PC (docs/link.md, "PC").
    handoff: Handoff,
    /// What to send on the connection, while there is one (the apps' `up`).
    outbox: Mutex<Option<mpsc::UnboundedSender<String>>>,
    /// The connected server takes `up`.
    takes_up: AtomicBool,
}

impl ServerLink {
    /// Reads the saved server and starts the connection (also when none is set: it waits for one).
    pub fn start(app: &AppHandle) -> Self {
        let url = store::server_url();
        let device = store::device_id(new_device_id).unwrap_or_else(|e| {
            eprintln!("pinohub: cannot keep the device ID ({e}); using one for this run");
            new_device_id()
        });
        let (tx, rx) = watch::channel(url.clone());
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .unwrap_or_default();
        let link = Self {
            inner: Arc::new(Inner {
                status: Mutex::new(ServerStatus {
                    url,
                    state: "off",
                    ..Default::default()
                }),
                url: tx,
                device,
                http,
                handoff: Handoff::default(),
                outbox: Mutex::new(None),
                takes_up: AtomicBool::new(false),
            }),
        };
        super::handoff::listen(link.clone());
        tauri::async_runtime::spawn(run(app.clone(), link.clone(), rx));
        link
    }

    pub fn status(&self) -> ServerStatus {
        self.inner
            .status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    fn update(&self, change: impl FnOnce(&mut ServerStatus)) {
        let changed = match self.inner.status.lock() {
            Ok(mut s) => {
                let before = (s.url.clone(), s.state, s.login.clone());
                change(&mut s);
                (before != (s.url.clone(), s.state, s.login.clone())).then(|| s.clone())
            }
            Err(_) => None,
        };
        // The running apps hear of it (outside the lock)
        if let Some(s) = changed {
            self.inner.handoff.server_changed(&s);
        }
    }

    /// A new address: the connection starts over with it at once (empty: none).
    pub fn set_url(&self, url: String) {
        self.update(|s| {
            *s = ServerStatus {
                url: url.clone(),
                state: if url.is_empty() { "off" } else { "connecting" },
                ..Default::default()
            }
        });
        self.inner.url.send_replace(url);
    }

    pub fn device(&self) -> &str {
        &self.inner.device
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.inner.http
    }

    pub fn handoff(&self) -> &Handoff {
        &self.inner.handoff
    }

    /// Sends an app's message to the server. Err: `not_connected` or `server_old`.
    pub fn send_up(&self, app: &str, data: &Value) -> Result<(), &'static str> {
        if self.status().state != "connected" {
            return Err("not_connected");
        }
        if !self.inner.takes_up.load(Ordering::Relaxed) {
            return Err("server_old");
        }
        let outbox = self.inner.outbox.lock().map_err(|_| "not_connected")?;
        let tx = outbox.as_ref().ok_or("not_connected")?;
        tx.send(protocol::up(app, data))
            .map_err(|_| "not_connected")
    }

    /// The server's address while connected; otherwise the reason it cannot be used.
    pub fn server(&self) -> Result<String, String> {
        let s = self.status();
        if s.state == "connected" {
            Ok(s.url)
        } else {
            Err("サーバーに接続していません".into())
        }
    }
}

fn new_device_id() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        // No OS randomness: still unique enough for one PC
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        for (i, b) in now
            .as_nanos()
            .to_le_bytes()
            .iter()
            .cycle()
            .take(32)
            .enumerate()
        {
            bytes[i] = b.wrapping_add(i as u8).wrapping_mul(31);
        }
    }
    protocol::device_id_from(bytes)
}

/// The name the server shows for this PC (its host name).
fn device_name() -> String {
    #[cfg(target_os = "linux")]
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        "PC".into()
    } else {
        name.chars().take(100).collect()
    }
}

const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };

async fn run(app: AppHandle, link: ServerLink, mut url: watch::Receiver<String>) {
    let mut backoff = MIN_BACKOFF;
    loop {
        let server = url.borrow_and_update().clone();
        if server.is_empty() {
            link.update(|s| {
                *s = ServerStatus {
                    state: "off",
                    ..Default::default()
                }
            });
            if url.changed().await.is_err() {
                return;
            }
            continue;
        }
        link.update(|s| {
            s.url = server.clone();
            s.state = "connecting";
        });
        let why = tokio::select! {
            why = session(&app, &link, &server) => why,
            changed = url.changed() => {
                if changed.is_err() {
                    return;
                }
                backoff = MIN_BACKOFF;
                continue;
            }
        };
        if let Ok(mut o) = link.inner.outbox.lock() {
            *o = None;
        }
        link.inner.takes_up.store(false, Ordering::Relaxed);
        let was_connected = link.status().state == "connected";
        eprintln!("pinohub: server connection lost: {why}");
        link.update(|s| {
            s.state = "connecting";
            s.login.clear();
            // A connection that worked and then closed is not an error to show; a server that said
            // why before closing keeps its own words
            if !was_connected && !(why == CLOSED && !s.error.is_empty()) {
                s.error = why;
            }
        });
        if was_connected {
            backoff = MIN_BACKOFF;
        }
        let wait = backoff;
        backoff = (backoff * 2).min(MAX_BACKOFF);
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            changed = url.changed() => {
                if changed.is_err() {
                    return;
                }
                backoff = MIN_BACKOFF;
            }
        }
    }
}

/// One connection, until it is lost; returns why.
async fn session(app: &AppHandle, link: &ServerLink, server: &str) -> String {
    let ws = match tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async(protocol::ws_url(server)),
    )
    .await
    {
        Err(_) => return "サーバーに接続できません（時間切れ）".into(),
        Ok(Err(e)) => return connect_error(&e),
        Ok(Ok((ws, _))) => ws,
    };
    let (mut sink, mut stream) = ws.split();
    let hello = protocol::hello(link.device(), &device_name(), PLATFORM);
    if let Err(e) = sink.send(Message::text(hello)).await {
        return connect_error(&e);
    }
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    // The apps' messages go out on this connection only: a new one starts with an empty outbox
    link.inner.takes_up.store(false, Ordering::Relaxed);
    if let Ok(mut o) = link.inner.outbox.lock() {
        *o = Some(out_tx);
    }
    loop {
        tokio::select! {
            next = tokio::time::timeout(SILENCE, stream.next()) => {
                let text = match next {
                    Err(_) => return "サーバーからの応答がありません".into(),
                    Ok(None) | Ok(Some(Ok(Message::Close(_)))) => return CLOSED.into(),
                    Ok(Some(Err(e))) => return connect_error(&e),
                    Ok(Some(Ok(Message::Text(t)))) => t,
                    Ok(Some(Ok(_))) => continue,
                };
                match protocol::parse(&text) {
                    Incoming::Ready { login, up } => {
                        eprintln!("pinohub: connected to the server as {login}");
                        link.inner.takes_up.store(up, Ordering::Relaxed);
                        link.update(|s| {
                            s.state = "connected";
                            s.login = login;
                            s.error.clear();
                        });
                    }
                    Incoming::Msg { seq, app: to, at, data } => {
                        deliver(app, link, seq, &to, at, &data);
                        if let Err(e) = sink.send(Message::text(protocol::ack(seq))).await {
                            return connect_error(&e);
                        }
                    }
                    Incoming::Error { message } => {
                        eprintln!("pinohub: server: {message}");
                        link.update(|s| s.error = message);
                    }
                    Incoming::Unknown => {}
                }
            }
            Some(text) = out_rx.recv() => {
                if let Err(e) = sink.send(Message::text(text)).await {
                    return connect_error(&e);
                }
            }
            _ = ping.tick() => {
                if let Err(e) = sink.send(Message::Ping(Default::default())).await {
                    return connect_error(&e);
                }
            }
        }
    }
}

/// A message from the server: pinohub's own become notifications (and the clips screen reads again);
/// another app's goes to that app when it runs (confirmed either way: the server does not keep it).
fn deliver(app: &AppHandle, link: &ServerLink, seq: i64, to: &str, at: i64, data: &Value) {
    if to != "pinohub" {
        let n = link.handoff().deliver(to, seq, at, data);
        if n == 0 {
            eprintln!("pinohub: a message for {to} (not running: not handed on)");
        }
        return;
    }
    let kind = data.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "clip" || kind == "clip_deleted" {
        let _ = app.emit(CLIPS_EVENT, data);
    }
    let login = link.status().login;
    // A text the user copied on another of their devices: on this PC's clipboard, no notification
    if kind == "clip" {
        if let Some(clip) = data
            .get("clip")
            .filter(|c| is_synced_text(c, link.device(), &login))
        {
            let (app, link, clip) = (app.clone(), link.clone(), clip.clone());
            tauri::async_runtime::spawn(async move {
                let put = match link.clip_text(&clip).await {
                    Ok(text) => super::clipsync::put(&app, text),
                    Err(e) => Err(e),
                };
                if let Err(e) = put {
                    eprintln!("pinohub: cannot put the clip on the clipboard: {e}");
                }
            });
        }
    }
    if let Some(n) = notice(data, link.device(), &login) {
        let app = app.clone();
        // The OS's notification service can be slow to answer: not on the connection's task
        tauri::async_runtime::spawn_blocking(move || {
            use tauri_plugin_notification::NotificationExt;
            if let Err(e) = app
                .notification()
                .builder()
                .title(n.title)
                .body(n.body)
                .show()
            {
                eprintln!("pinohub: cannot show the notification: {e}");
            }
        });
    }
}

fn connect_error(e: &tungstenite::Error) -> String {
    match e {
        tungstenite::Error::Http(res) => match res.status().as_u16() {
            401 | 403 => "サーバーがこのデバイスを tailnet の利用者として確認できません".into(),
            404 => "サーバーに Pinohub の機能がありません（サーバーの更新が必要です）".into(),
            code => format!("サーバーに接続できません（HTTP {code}）"),
        },
        e => format!("サーバーに接続できません（{e}）"),
    }
}
