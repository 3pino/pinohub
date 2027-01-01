use super::clips::SHORT;
use super::handoff::{server_line, Handoff};
use super::messages::{is_synced, notice, of_clip, textless, with_text, Notice};
use super::protocol::{self, Incoming};
use super::reach::Reach;
use super::ServerStatus;
use crate::apps::versions::{self, Versions};
use crate::data::store;
use crate::device_name;
use crate::tunnel::{proxy_url, Route, Tunnel};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const MIN_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The server pings every minute; nothing for this long: the connection is gone.
const SILENCE: Duration = Duration::from_secs(150);
const PING_EVERY: Duration = Duration::from_secs(45);
const CLOSED: &str = "サーバーが接続を閉じました";

/// `{ type, id }`: a clip came or went.
pub const CLIPS_EVENT: &str = "pinohub://clips";

/// What other devices of the user send to this one, through the server.
#[derive(Debug, Clone)]
pub enum PeerEvent {
    /// A new connection to a server that hands `peer` on.
    Ready,
    Message {
        from: String,
        name: String,
        data: Value,
    },
    /// A message sent to `to` went nowhere: it is not connected.
    Gone { to: String },
}

#[derive(Clone)]
pub struct ServerLink {
    inner: Arc<Inner>,
}

struct Inner {
    status: Mutex<ServerStatus>,
    url: watch::Sender<String>,
    device: String,
    /// The HTTP client for the OS's network; [`ServerLink::http`] gives the one for the proxy while the route is one.
    http: reqwest::Client,
    proxied: Mutex<Option<(u16, reqwest::Client)>>,
    route: watch::Receiver<Route>,
    tunnel: Tunnel,
    handoff: Handoff,
    /// What the apps were last told of the tailnet.
    told: Mutex<Reach>,
    /// Some only while there is a connection.
    outbox: Mutex<Option<mpsc::UnboundedSender<String>>>,
    /// Told when the address, the state or the login changes.
    changes: watch::Sender<()>,
    peers: broadcast::Sender<PeerEvent>,
    /// The server of the present connection hands `peer` on.
    takes_peer: AtomicBool,
}

impl ServerLink {
    /// Also when no server is set: it waits for one.
    pub fn start(app: &AppHandle, tunnel: &Tunnel) -> Self {
        let route = tunnel.route();
        let url = store::server_url();
        let device = store::device_id(new_device_id).unwrap_or_else(|e| {
            crate::diag::warn(
                "server",
                &format!("cannot keep the device ID ({e}); using one for this run"),
            );
            new_device_id()
        });
        let (tx, rx) = watch::channel(url.clone());
        let http = http_client(None);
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
                proxied: Mutex::new(None),
                route: route.clone(),
                tunnel: tunnel.clone(),
                handoff: Handoff::default(),
                told: Mutex::default(),
                outbox: Mutex::new(None),
                changes: watch::channel(()).0,
                peers: broadcast::channel(64).0,
                takes_peer: AtomicBool::new(false),
            }),
        };
        super::handoff::listen(link.clone());
        tauri::async_runtime::spawn(follow_tailnet(link.clone(), tunnel.changes()));
        tauri::async_runtime::spawn(follow_name(link.clone()));
        tauri::async_runtime::spawn(run(app.clone(), link.clone(), rx, route));
        link
    }

    pub fn reach(&self, url: &str) -> Reach {
        Reach::of(&self.inner.tunnel.status(), url)
    }

    fn tell(&self) {
        self.inner.handoff.server_changed(|| {
            let status = self.status();
            let reach = self.reach(&status.url);
            if let Ok(mut told) = self.inner.told.lock() {
                told.clone_from(&reach);
            }
            self.line("server", &status, &reach)
        });
    }

    pub(super) fn line(&self, kind: &str, status: &ServerStatus, reach: &Reach) -> String {
        let name = device_name::shown();
        server_line(kind, status, self.proxy_url(), reach, (self.device(), &name))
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
                before != (s.url.clone(), s.state, s.login.clone())
            }
            Err(_) => false,
        };
        // The running apps hear of it (outside the lock)
        if changed {
            self.tell();
            self.inner.changes.send_replace(());
        }
    }

    pub fn changes(&self) -> watch::Receiver<()> {
        self.inner.changes.subscribe()
    }

    pub fn route(&self) -> Route {
        self.inner.route.borrow().clone()
    }

    /// The connection starts over with it at once. Empty: no server.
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

    /// For a settings.jsonc which was edited: the connection starts over only when the address changed.
    pub fn follow_url(&self, url: String) {
        let changed = *self.inner.url.borrow() != url;
        if changed {
            self.set_url(url);
        }
    }

    pub fn device(&self) -> &str {
        &self.inner.device
    }

    /// The client for the server's HTTP API: through the core's proxy while that carries the traffic.
    pub fn http(&self) -> reqwest::Client {
        let Route::Proxy(port) = *self.inner.route.borrow() else {
            return self.inner.http.clone();
        };
        let Ok(mut cached) = self.inner.proxied.lock() else {
            return http_client(Some(port));
        };
        match &*cached {
            Some((p, client)) if *p == port => client.clone(),
            _ => {
                let client = http_client(Some(port));
                *cached = Some((port, client.clone()));
                client
            }
        }
    }

    /// The SOCKS5 proxy of the tailnet core while it carries the traffic (what the apps are told).
    pub fn proxy_url(&self) -> Option<String> {
        match *self.inner.route.borrow() {
            Route::Proxy(port) => Some(proxy_url(port)),
            _ => None,
        }
    }

    pub fn handoff(&self) -> &Handoff {
        &self.inner.handoff
    }

    /// Err: `not_connected`.
    pub fn send_up(&self, app: &str, data: &Value) -> Result<(), &'static str> {
        self.send(protocol::up(app, data))
    }

    /// Err: `not_connected`.
    pub fn send_peer(&self, to: &str, data: &Value) -> Result<(), &'static str> {
        if !self.takes_peer() {
            return Err("not_connected");
        }
        self.send(protocol::peer(to, data))
    }

    pub fn peers(&self) -> broadcast::Receiver<PeerEvent> {
        self.inner.peers.subscribe()
    }

    pub fn takes_peer(&self) -> bool {
        self.inner.takes_peer.load(Ordering::Relaxed)
    }

    fn send(&self, text: String) -> Result<(), &'static str> {
        if self.status().state != "connected" {
            return Err("not_connected");
        }
        let outbox = self.inner.outbox.lock().map_err(|_| "not_connected")?;
        let tx = outbox.as_ref().ok_or("not_connected")?;
        tx.send(text).map_err(|_| "not_connected")
    }

    pub fn server(&self) -> Result<String, String> {
        let s = self.status();
        if s.state == "connected" {
            Ok(s.url)
        } else {
            Err("サーバーに接続していません".into())
        }
    }
}

fn http_client(proxy: Option<u16>) -> reqwest::Client {
    let mut builder = reqwest::Client::builder().connect_timeout(CONNECT_TIMEOUT);
    if let Some(url) = proxy.and_then(|port| reqwest::Proxy::all(proxy_url(port)).ok()) {
        builder = builder.proxy(url);
    }
    builder.build().unwrap_or_default()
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

/// The running apps also hear when the tailnet changes (and only then: the core's state is read every few seconds).
async fn follow_tailnet(link: ServerLink, mut changes: watch::Receiver<()>) {
    while changes.changed().await.is_ok() {
        let reach = link.reach(&link.status().url);
        if link.inner.told.lock().is_ok_and(|told| *told != reach) {
            link.tell();
        }
    }
}

/// Also with no server set.
async fn follow_name(link: ServerLink) {
    let mut changes = device_name::changes();
    while changes.changed().await.is_ok() {
        link.tell();
    }
}

const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };

async fn run(
    app: AppHandle,
    link: ServerLink,
    mut url: watch::Receiver<String>,
    mut route: watch::Receiver<Route>,
) {
    let mut backoff = MIN_BACKOFF;
    // The reason last written to the log: the same failure on every retry is written once
    let mut logged: Option<String> = None;
    let mut installed = versions::watch();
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
        let via = route.borrow_and_update().clone();
        link.update(|s| {
            s.url = server.clone();
            s.state = "connecting";
        });
        // The tailnet core carries the traffic but cannot yet (it starts, or needs the user): wait for it
        // instead of trying and failing
        if let Route::Waiting(why) = &via {
            link.update(|s| s.error = why.clone());
            tokio::select! {
                changed = url.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                changed = route.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
            }
            backoff = MIN_BACKOFF;
            continue;
        }
        // The hello says the versions: read them before the first connection
        let _ = installed.wait_for(Option::is_some).await;
        let reported = installed.borrow_and_update().clone().unwrap_or_default();
        let name = device_name::shown();
        let why = tokio::select! {
            why = session(&app, &link, &server, &via, &name, &reported) => Some(why),
            _ = url.changed() => None,
            _ = route.changed() => None,
            // The server learns the name and the versions with the hello: a new connection for new ones
            _ = renamed(&name) => None,
            Ok(()) = installed.changed() => None,
        };
        if let Ok(mut o) = link.inner.outbox.lock() {
            *o = None;
        }
        link.inner.takes_peer.store(false, Ordering::Relaxed);
        let Some(why) = why else {
            // The next loop uses the latest address and route, with no state from the old connection.
            link.update(|s| {
                s.state = if s.url.is_empty() {
                    "off"
                } else {
                    "connecting"
                };
                s.login.clear();
                s.error.clear();
            });
            backoff = MIN_BACKOFF;
            continue;
        };
        let was_connected = link.status().state == "connected";
        if was_connected || logged.as_ref() != Some(&why) {
            let via = match &via {
                Route::Proxy(_) => "the tailnet core's proxy",
                _ => "the OS's network",
            };
            crate::diag::warn_change("server", &format!("connection lost (via {via}): {why}"));
            logged = Some(why.clone());
        }
        link.update(|s| {
            s.state = "connecting";
            s.login.clear();
            // A connection that worked and then closed is not an error to show; a server that said
            // why before closing keeps its own words
            let server_said_why = why == CLOSED && !s.error.is_empty();
            if !was_connected && !server_said_why {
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
            changed = route.changed() => {
                if changed.is_err() {
                    return;
                }
                backoff = MIN_BACKOFF;
            }
        }
    }
}

async fn renamed(sent: &str) {
    let mut changes = device_name::changes();
    while device_name::shown() == sent {
        if changes.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Returns why the connection was lost.
async fn session(
    app: &AppHandle,
    link: &ServerLink,
    server: &str,
    via: &Route,
    name: &str,
    versions: &Versions,
) -> String {
    let ws = match tokio::time::timeout(CONNECT_TIMEOUT, open(server, via)).await {
        Err(_) => return "サーバーに接続できません（時間切れ）".into(),
        Ok(Err(why)) => return why,
        Ok(Ok(ws)) => ws,
    };
    let (mut sink, mut stream) = ws.split();
    let hello = protocol::hello(link.device(), name, PLATFORM, versions);
    if let Err(e) = sink.send(Message::text(hello)).await {
        return connect_error(&e);
    }
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    // The apps' messages go out on this connection only: a new one starts with an empty outbox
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
                    Incoming::Ready { login, peer } => {
                        crate::diag::info_change("server", &format!("connected as {login}"));
                        link.inner.takes_peer.store(peer, Ordering::Relaxed);
                        link.update(|s| {
                            s.state = "connected";
                            s.login = login;
                            s.error.clear();
                        });
                        if peer {
                            let _ = link.inner.peers.send(PeerEvent::Ready);
                        }
                    }
                    Incoming::Peer { from, name, data } => {
                        let _ = link.inner.peers.send(PeerEvent::Message { from, name, data });
                    }
                    Incoming::PeerGone { to } => {
                        let _ = link.inner.peers.send(PeerEvent::Gone { to });
                    }
                    Incoming::Msg { seq, app: to, at, data } => {
                        deliver(app, link, seq, &to, at, &data);
                        if let Err(e) = sink.send(Message::text(protocol::ack(seq))).await {
                            return connect_error(&e);
                        }
                    }
                    Incoming::Error { message } => {
                        crate::diag::warn("server", &format!("the server says: {message}"));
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

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// The WebSocket to the server: straight, or through the tailnet core's SOCKS5 proxy (which also finds the
/// tailnet's names, so the host goes to it as a name).
async fn open(
    server: &str,
    via: &Route,
) -> Result<WebSocketStream<MaybeTlsStream<Box<dyn Io>>>, String> {
    let request = protocol::ws_url(server)
        .into_client_request()
        .map_err(|e| connect_error(&e))?;
    let uri = request.uri().clone();
    let host = uri
        .host()
        .ok_or("サーバーのアドレスにホスト名がありません")?
        .trim_matches(['[', ']'])
        .to_owned();
    let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
        Some("wss") => 443,
        _ => 80,
    });
    let stream: Box<dyn Io> = match via {
        Route::Proxy(proxy) => Box::new(
            tokio_socks::tcp::Socks5Stream::connect(("127.0.0.1", *proxy), (host.as_str(), port))
                .await
                .map_err(|e| format!("tailnet のプロキシ経由で接続できません（{e}）"))?,
        ),
        _ => Box::new(
            TcpStream::connect((host.as_str(), port))
                .await
                .map_err(|e| format!("サーバーに接続できません（{e}）"))?,
        ),
    };
    let (ws, _) = tokio_tungstenite::client_async_tls(request, stream)
        .await
        .map_err(|e| connect_error(&e))?;
    Ok(ws)
}

/// A message is confirmed whether or not its app runs: the server does not keep it.
fn deliver(app: &AppHandle, link: &ServerLink, seq: i64, to: &str, at: i64, data: &Value) {
    if to != "pinohub" {
        let n = link.handoff().deliver(to, seq, at, data);
        if n == 0 {
            crate::diag::info(
                "server",
                &format!("a message for {to} (not running: not handed on)"),
            );
        }
        return;
    }
    let kind = data.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "sync" {
        crate::sync::pushed(app, data);
    }
    if kind == "clip" || kind == "clip_deleted" {
        let _ = app.emit(CLIPS_EVENT, data);
    }
    let login = link.status().login;
    // A text or a picture from another of the user's devices: on this PC's clipboard, no notification
    if kind == "clip" {
        if let Some(clip) = data
            .get("clip")
            .filter(|c| is_synced(c, link.device(), &login))
        {
            // Numbered now, in the order the clips come: the last one stays, however long each takes to read
            let number = super::clipsync::expect();
            let (app, link, clip, login) = (app.clone(), link.clone(), clip.clone(), login.clone());
            tauri::async_runtime::spawn(async move {
                if let Err(e) = link.receive(&app, &clip, number).await {
                    crate::diag::warn("clip", &format!("cannot put a clip on the clipboard: {e}"));
                    // A picture which cannot be put there is told of, as a file is
                    if clip["kind"] == "image" {
                        let n = of_clip(&clip, &login);
                        tauri::async_runtime::spawn_blocking(move || show(&app, n));
                    }
                }
            });
        }
    }
    if let Some(n) = notice(data, link.device(), &login) {
        let (app, link, data) = (app.clone(), link.clone(), data.clone());
        tauri::async_runtime::spawn(async move {
            // A large text does not come with the message: it is read, so that it shows as a small one does
            let read = match textless(&data) {
                Some(clip) => tokio::time::timeout(SHORT, link.clip_text(clip)).await.ok(),
                None => None,
            };
            let n = match read {
                Some(Ok(text)) => {
                    notice(&with_text(&data, text), link.device(), &login).unwrap_or(n)
                }
                _ => n,
            };
            // The OS's notification service can be slow to answer: not on the connection's task
            tauri::async_runtime::spawn_blocking(move || show(&app, n));
        });
    }
}

fn show(app: &AppHandle, n: Notice) {
    use tauri_plugin_notification::NotificationExt;
    if let Err(e) = app
        .notification()
        .builder()
        .title(n.title)
        .body(n.body)
        .show()
    {
        crate::diag::warn("server", &format!("cannot show the notification: {e}"));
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// The proxy of the tailnet core is a SOCKS5 proxy that finds the names itself: the server's name must reach it
    /// as a name (`socks5h`), and the WebSocket must work over the tunnel it makes.
    #[tokio::test]
    async fn the_websocket_goes_through_the_socks_proxy_with_the_name() {
        let ws_server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_port = ws_server.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (stream, _) = ws_server.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            ws.send(Message::text("hello")).await.unwrap();
            let _ = ws.next().await;
        });

        let socks = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_port = socks.local_addr().unwrap().port();
        let asked = tokio::spawn(async move {
            let (mut c, _) = socks.accept().await.unwrap();
            let mut head = [0u8; 2];
            c.read_exact(&mut head).await.unwrap();
            let mut methods = vec![0u8; head[1] as usize];
            c.read_exact(&mut methods).await.unwrap();
            c.write_all(&[5, 0]).await.unwrap();
            let mut req = [0u8; 4];
            c.read_exact(&mut req).await.unwrap();
            assert_eq!(req[3], 3, "the address is a name");
            let mut len = [0u8; 1];
            c.read_exact(&mut len).await.unwrap();
            let mut name = vec![0u8; len[0] as usize];
            c.read_exact(&mut name).await.unwrap();
            let mut port = [0u8; 2];
            c.read_exact(&mut port).await.unwrap();
            let mut onward = TcpStream::connect(("127.0.0.1", ws_port)).await.unwrap();
            c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
            let _ = tokio::io::copy_bidirectional(&mut c, &mut onward).await;
            (String::from_utf8(name).unwrap(), u16::from_be_bytes(port))
        });

        let server = format!("http://pc.tailnet.example:{ws_port}");
        let mut ws = open(&server, &Route::Proxy(socks_port))
            .await
            .expect("connected through the proxy");
        match ws.next().await {
            Some(Ok(Message::Text(t))) => assert_eq!(t.as_str(), "hello"),
            other => panic!("{other:?}"),
        }
        drop(ws);
        let (name, port) = asked.await.unwrap();
        assert_eq!((name.as_str(), port), ("pc.tailnet.example", ws_port));
    }

    #[tokio::test]
    async fn without_the_proxy_the_connection_is_direct_and_a_refusal_says_so() {
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let err = open(&format!("http://127.0.0.1:{port}"), &Route::Direct)
            .await
            .err()
            .expect("nothing listens");
        assert!(err.starts_with("サーバーに接続できません"), "{err}");
        let err = open(&format!("http://pc:{port}"), &Route::Proxy(port))
            .await
            .err()
            .expect("no proxy");
        assert!(err.contains("プロキシ"), "{err}");
    }
}
