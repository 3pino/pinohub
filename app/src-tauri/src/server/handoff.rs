//! PC: the running 3pino Works apps connect to pinohub here, to get their messages from the server and
//! to send theirs (`up`) on pinohub's connection. The Android side is `link/LinkProvider.kt` and the
//! broadcasts; the rules are in development/link.md ("PC").
//!
//! - Linux: a Unix domain socket, `<runtime folder>/pinohub/link.sock` (`$XDG_RUNTIME_DIR`; without
//!   one, the config folder). The folder is the user's own (0700)
//! - Windows: the named pipe `\\.\pipe\pinohub-link-<the user's SID>`, open to that user only
//!
//! One JSON object per line (UTF-8, at most [`MAX_LINE`] bytes):
//!
//! ```text
//! app     -> {"type":"hello","app":"offsave"}
//! pinohub -> {"type":"ready","v":1,"url":"http://…","state":"connected","login":"alice@github","proxy":"socks5h://127.0.0.1:41234",
//!             "tailnet":"running","server_peer":"online","problem":"","device_id":"pc-…","device_name":"main-ubu24"}
//! pinohub -> {"type":"push","v":1,"app":"offsave","seq":12,"at":1765400000000,"data":{…}}
//! pinohub -> {"type":"server",…the same items as `ready`}   (when one changes)
//! app     -> {"type":"up","id":1,"data":{…}}
//! pinohub -> {"type":"up_result","id":1,"ok":true,"reason":""}
//! ```
//!
//! Anyone who can connect is the user's own process (the folder's and the pipe's permissions), and
//! is taken at its word for its app name: unlike Android, a PC has no signature to check.

use super::reach::Reach;
use super::{ServerLink, ServerStatus};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

/// The interface's version (`v`), as on Android.
pub const VERSION: i64 = 1;
/// The longest line either side sends.
pub const MAX_LINE: usize = 256 * 1024;

/// The apps connected now.
#[derive(Default)]
pub struct Handoff {
    clients: Mutex<Vec<Client>>,
    next: AtomicU64,
}

struct Client {
    id: u64,
    app: String,
    tx: mpsc::UnboundedSender<String>,
}

impl Handoff {
    /// Hands a message to every running copy of [app]; how many got it.
    pub fn deliver(&self, app: &str, seq: i64, at: i64, data: &Value) -> usize {
        let line = json!({"type": "push", "v": VERSION, "app": app, "seq": seq, "at": at, "data": data})
            .to_string();
        let Ok(clients) = self.clients.lock() else {
            return 0;
        };
        clients
            .iter()
            .filter(|c| c.app == app && c.tx.send(line.clone()).is_ok())
            .count()
    }

    /// Tells every app that the server, the connection to it or the tailnet changed. [line] reads them while no
    /// app can be added and no other change told, so what an app heard last is how they are.
    pub fn server_changed(&self, line: impl FnOnce() -> String) {
        if let Ok(clients) = self.clients.lock() {
            let line = line();
            for c in clients.iter() {
                let _ = c.tx.send(line.clone());
            }
        }
    }

    /// Adds a connected app, [first] being the first line it gets (read as in [`Handoff::server_changed`]: a
    /// change after it is told to the app too).
    fn add(
        &self,
        app: &str,
        tx: mpsc::UnboundedSender<String>,
        first: impl FnOnce() -> String,
    ) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut clients) = self.clients.lock() {
            let _ = tx.send(first());
            clients.push(Client {
                id,
                app: app.to_owned(),
                tx,
            });
        }
        id
    }

    fn remove(&self, id: u64) {
        if let Ok(mut clients) = self.clients.lock() {
            clients.retain(|c| c.id != id);
        }
    }
}

/// `proxy`: the SOCKS5 proxy (`socks5h://127.0.0.1:<port>`) the tailnet is reached through while pinohub's own
/// core carries it; `null` when the OS's network (or the OS's Tailscale) does. `device`: this PC's Pinohub id and
/// the name it is shown by.
pub(super) fn server_line(
    kind: &str,
    s: &ServerStatus,
    proxy: Option<String>,
    reach: &Reach,
    device: (&str, &str),
) -> String {
    let (id, name) = device;
    json!({"type": kind, "v": VERSION, "url": s.url, "state": s.state, "login": s.login, "proxy": proxy,
           "tailnet": reach.tailnet, "server_peer": reach.server_peer, "problem": reach.problem,
           "device_id": id, "device_name": name})
    .to_string()
}

/// An app's name as the server knows it: `a-z`, `0-9` and `-`, up to 32. Not pinohub's own.
fn app_name(v: &Value) -> Option<String> {
    let name = v.get("app")?.as_str()?;
    let ok = !name.is_empty()
        && name.len() <= 32
        && name != "pinohub"
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok.then(|| name.to_owned())
}

/// Reads one line (without the newline). None: the end, or a line too long.
async fn read_line<R: AsyncRead + Unpin>(r: &mut BufReader<R>, buf: &mut Vec<u8>) -> Option<()> {
    buf.clear();
    let n = (&mut *r)
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', buf)
        .await
        .ok()?;
    if n == 0 || (buf.len() > MAX_LINE) {
        return None;
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    Some(())
}

/// One app's connection, until it closes.
async fn serve<S: AsyncRead + AsyncWrite + Send + 'static>(link: ServerLink, stream: S) {
    let (r, mut w) = tokio::io::split(stream);
    let mut r = BufReader::new(r);
    let mut buf = Vec::new();
    // The first line names the app
    let app = match read_line(&mut r, &mut buf).await {
        Some(()) => serde_json::from_slice::<Value>(&buf)
            .ok()
            .filter(|v| v.get("type").and_then(Value::as_str) == Some("hello"))
            .and_then(|v| app_name(&v)),
        None => return,
    };
    let Some(app) = app else {
        let line = json!({"type": "error", "message": "hello with the app's name first"}).to_string();
        let _ = w.write_all(format!("{line}\n").as_bytes()).await;
        return;
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let id = link.handoff().add(&app, tx.clone(), || {
        let status = link.status();
        let reach = link.reach(&status.url);
        link.line("ready", &status, &reach)
    });
    let writer = tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if w.write_all(line.as_bytes()).await.is_err()
                || w.write_all(b"\n").await.is_err()
                || w.flush().await.is_err()
            {
                break;
            }
        }
    });
    while read_line(&mut r, &mut buf).await.is_some() {
        let Ok(v) = serde_json::from_slice::<Value>(&buf) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("up") {
            continue;
        }
        let answer = match v.get("data") {
            Some(data @ Value::Object(_)) => link.send_up(&app, data),
            _ => Err("bad_json"),
        };
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        let line = json!({"type": "up_result", "id": id, "ok": answer.is_ok(), "reason": answer.err().unwrap_or("")});
        let _ = tx.send(line.to_string());
    }
    link.handoff().remove(id);
    drop(tx);
    writer.abort();
}

/// Starts listening (in the background). A failure is logged: pinohub works on without it.
pub fn listen(link: ServerLink) {
    tauri::async_runtime::spawn(async move {
        if let Err(e) = imp::listen(link).await {
            crate::diag::warn(
                "server",
                &format!("the apps cannot connect to pinohub on this PC: {e}"),
            );
        }
    });
}

#[cfg(unix)]
mod imp {
    use super::{failed, serve, ServerLink};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::path::PathBuf;
    use tokio::net::{UnixListener, UnixStream};

    /// `<runtime folder>/pinohub/link.sock`.
    pub fn socket_path() -> Option<PathBuf> {
        let base = dirs::runtime_dir().or_else(dirs::config_dir)?;
        Some(base.join("pinohub").join("link.sock"))
    }

    pub async fn listen(link: ServerLink) -> std::io::Result<()> {
        let path = socket_path().ok_or_else(|| std::io::Error::other("no folder for the socket"))?;
        let dir = path.parent().expect("a file in a folder");
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        if path.exists() {
            // Another pinohub that answers keeps it; a socket left from before goes
            if UnixStream::connect(&path).await.is_ok() {
                return Err(std::io::Error::other("another pinohub is listening"));
            }
            std::fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(serve(link.clone(), stream));
                }
                // One failure (out of descriptors, an app gone at once) does not stop the listening
                Err(e) => failed(&e).await,
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{failed, serve, ServerLink};
    use std::ffi::c_void;
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// The user's SID as text (`S-1-5-21-…`).
    fn user_sid() -> std::io::Result<String> {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u8; len as usize];
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as *mut c_void, len, &mut len);
            CloseHandle(token);
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let n = (0..).take_while(|&i| *text.add(i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            LocalFree(text as *mut c_void);
            Ok(sid)
        }
    }

    pub fn pipe_name(sid: &str) -> String {
        format!(r"\\.\pipe\pinohub-link-{sid}")
    }

    /// Only this user (and the system) may open the pipe.
    struct Security {
        attrs: SECURITY_ATTRIBUTES,
        descriptor: PSECURITY_DESCRIPTOR,
    }

    // The descriptor is only read after it is made
    unsafe impl Send for Security {}
    unsafe impl Sync for Security {}

    impl Security {
        fn for_user(sid: &str) -> std::io::Result<Self> {
            let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(Self {
                attrs: SECURITY_ATTRIBUTES {
                    nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: descriptor,
                    bInheritHandle: 0,
                },
                descriptor,
            })
        }

        fn create(&mut self, name: &str, first: bool) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
            let mut options = ServerOptions::new();
            options.first_pipe_instance(first).reject_remote_clients(true);
            unsafe { options.create_with_security_attributes_raw(name, &mut self.attrs as *mut _ as *mut c_void) }
        }
    }

    impl Drop for Security {
        fn drop(&mut self) {
            unsafe { LocalFree(self.descriptor as *mut c_void) };
        }
    }

    pub async fn listen(link: ServerLink) -> std::io::Result<()> {
        let sid = user_sid()?;
        let name = pipe_name(&sid);
        let mut security = Security::for_user(&sid)?;
        // first: a pipe of that name already there (another pinohub, or someone else's) is not ours
        let mut server = security.create(&name, true)?;
        // One failure after that does not stop the listening: a new instance is made until one can be
        loop {
            let connection = server.connect().await;
            let next = loop {
                match security.create(&name, false) {
                    Ok(next) => break next,
                    Err(e) => failed(&e).await,
                }
            };
            let connected = std::mem::replace(&mut server, next);
            match connection {
                Ok(()) => {
                    tokio::spawn(serve(link.clone(), connected));
                }
                Err(e) => failed(&e).await,
            }
        }
    }
}

/// How long the listening waits after a failure: it may last (out of descriptors).
const AFTER_FAILURE: Duration = Duration::from_secs(1);

async fn failed(e: &std::io::Error) {
    crate::diag::warn_change("server", &format!("an app could not connect: {e}"));
    tokio::time::sleep(AFTER_FAILURE).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names_are_the_servers() {
        assert_eq!(app_name(&json!({"app": "offsave"})), Some("offsave".into()));
        assert_eq!(app_name(&json!({"app": "pinohub"})), None);
        assert_eq!(app_name(&json!({"app": ""})), None);
        assert_eq!(app_name(&json!({"app": "Off Save"})), None);
        assert_eq!(app_name(&json!({"app": "a".repeat(33)})), None);
        assert_eq!(app_name(&json!({})), None);
    }

    #[test]
    fn a_message_goes_to_that_apps_copies_only() {
        let h = Handoff::default();
        let (a, mut a_rx) = mpsc::unbounded_channel();
        let (b, mut b_rx) = mpsc::unbounded_channel();
        let a_id = h.add("offsave", a, || "ready a".into());
        h.add("disnans", b, || "ready b".into());
        // Each app's first line, then the changes
        h.server_changed(|| "changed".into());
        for (rx, ready) in [(&mut a_rx, "ready a"), (&mut b_rx, "ready b")] {
            assert_eq!(rx.try_recv().unwrap(), ready);
            assert_eq!(rx.try_recv().unwrap(), "changed");
        }
        assert_eq!(h.deliver("offsave", 3, 9, &json!({"n": 1})), 1);
        let got: Value = serde_json::from_str(&a_rx.try_recv().unwrap()).unwrap();
        assert_eq!(
            got,
            json!({"type": "push", "v": 1, "app": "offsave", "seq": 3, "at": 9, "data": {"n": 1}})
        );
        assert!(b_rx.try_recv().is_err());
        h.remove(a_id);
        assert_eq!(h.deliver("offsave", 4, 9, &json!({})), 0);
    }

    #[test]
    fn the_apps_are_told_of_the_tailnet_too() {
        let s = ServerStatus {
            url: "http://s:8100".into(),
            state: "connected",
            login: "a@github".into(),
            error: String::new(),
        };
        let reach = Reach {
            tailnet: "running",
            server_peer: "online",
            problem: "",
        };
        let line = server_line("ready", &s, None, &reach, ("pc-1", "main-ubu24"));
        let line: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            line,
            json!({"type": "ready", "v": 1, "url": "http://s:8100", "state": "connected", "login": "a@github",
                   "proxy": null, "tailnet": "running", "server_peer": "online", "problem": "",
                   "device_id": "pc-1", "device_name": "main-ubu24"})
        );
    }

    #[tokio::test]
    async fn lines_are_read_up_to_the_limit() {
        let mut r = BufReader::new(&b"{\"a\":1}\nnext"[..]);
        let mut buf = Vec::new();
        assert!(read_line(&mut r, &mut buf).await.is_some());
        assert_eq!(buf, b"{\"a\":1}");
        assert!(read_line(&mut r, &mut buf).await.is_some());
        assert_eq!(buf, b"next");
        assert!(read_line(&mut r, &mut buf).await.is_none());

        let long = vec![b'x'; MAX_LINE + 10];
        let mut r = BufReader::new(&long[..]);
        assert!(read_line(&mut r, &mut buf).await.is_none());
    }
}
