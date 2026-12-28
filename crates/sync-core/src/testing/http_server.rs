//! [`MemoryServer`] over HTTP, with the paths and errors of the real server, so that
//! [`HttpRemote`] and the JSON of the protocol are exercised. Only as much HTTP as that client
//! needs.

use std::any::Any;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use pinohub_sync_protocol::api::{
    self, code, ChangesQuery, ConflictList, ErrorBody, FolderList, JournalQuery, MissingRequest,
    MissingResponse, ShareEntries,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::memory::MemoryServer;
use super::TestServer;
use crate::remote::{JournalPart, Remote, RemoteError, RemoteResult};
use crate::HttpRemote;

pub struct HttpMemoryServer {
    memory: MemoryServer,
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn bad_request(message: impl ToString) -> RemoteError {
    RemoteError::Api {
        status: 400,
        code: code::BAD_REQUEST.into(),
        message: message.to_string(),
    }
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> RemoteResult<T> {
    serde_json::from_slice(body).map_err(bad_request)
}

fn json(value: &impl Serialize) -> RemoteResult<(u16, Vec<u8>)> {
    Ok((200, serde_json::to_vec(value).map_err(bad_request)?))
}

fn empty(result: RemoteResult<()>) -> RemoteResult<(u16, Vec<u8>)> {
    result.map(|()| (204, Vec::new()))
}

fn error(e: RemoteError) -> (u16, Vec<u8>) {
    let (status, code, message) = match e {
        RemoteError::FolderNotFound => (404, code::FOLDER_NOT_FOUND, String::new()),
        RemoteError::FolderMissing => (409, code::FOLDER_MISSING, String::new()),
        RemoteError::Unavailable(m) => (503, code::STORAGE_UNAVAILABLE, m),
        RemoteError::InsufficientStorage => (507, code::INSUFFICIENT_STORAGE, String::new()),
        RemoteError::HashMismatch => (422, code::HASH_MISMATCH, String::new()),
        RemoteError::NotFound => (404, code::NOT_FOUND, String::new()),
        RemoteError::Stale => (409, code::STALE, String::new()),
        RemoteError::UpgradeRequired => (426, code::UPGRADE_REQUIRED, String::new()),
        RemoteError::Offline(m) => (500, "internal", m),
        RemoteError::Api {
            status,
            code,
            message,
        } => return body(status, &code, message),
    };
    body(status, code, message)
}

fn body(status: u16, code: &str, message: String) -> (u16, Vec<u8>) {
    let body = ErrorBody {
        code: code.to_owned(),
        message,
    };
    (status, serde_json::to_vec(&body).unwrap_or_default())
}

fn route(
    remote: &impl Remote,
    method: &str,
    target: &str,
    content: Vec<u8>,
) -> RemoteResult<(u16, Vec<u8>)> {
    let url = reqwest::Url::parse(&format!("http://server{target}")).map_err(bad_request)?;
    let rest = url
        .path()
        .strip_prefix(api::APP_SETTINGS_BASE)
        .or_else(|| url.path().strip_prefix(api::BASE))
        .ok_or(RemoteError::NotFound)?;
    let parts: Vec<&str> = rest.trim_matches('/').split('/').collect();
    let query = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    match (method, parts.as_slice()) {
        ("GET", ["folders"]) => json(&FolderList {
            folders: remote.folders()?,
            removed: remote.removed_folders()?,
        }),
        ("POST", ["folders"]) => json(&remote.create_folder(&parse(&content)?)?),
        ("PATCH", ["folders", id]) => json(&remote.update_folder(id, &parse(&content)?)?),
        ("DELETE", ["folders", id]) => empty(remote.delete_folder(id)),
        ("GET", ["folders", id, "changes"]) => {
            let number = |name: &str| query(name).and_then(|v| v.parse::<u64>().ok());
            let changes = ChangesQuery {
                since: number("since").ok_or_else(|| bad_request("since"))?,
                head_seq: number("headSeq"),
                head_nonce: query("headNonce"),
            };
            json(&remote.changes(id, &changes)?)
        }
        ("POST", ["folders", id, "content", "missing"]) => {
            let request: MissingRequest = parse(&content)?;
            json(&MissingResponse {
                missing: remote.missing_content(id, &request.hashes)?,
            })
        }
        ("PUT", ["folders", id, "content", hash]) => {
            let size = content.len() as u64;
            empty(remote.upload(id, hash, size, Box::new(io::Cursor::new(content))))
        }
        ("GET", ["folders", id, "content", hash]) => {
            let mut bytes = Vec::new();
            remote.download(id, hash, &mut bytes)?;
            Ok((200, bytes))
        }
        ("POST", ["folders", id, "commit"]) => json(&remote.commit(id, &parse(&content)?)?),
        ("GET", ["folders", id, "conflicts"]) => json(&ConflictList {
            conflicts: remote.conflicts(id)?,
        }),
        ("POST", ["folders", id, "conflicts", conflict, "resolve"]) => {
            empty(remote.resolve(id, conflict, &parse(&content)?))
        }
        ("GET", ["folders", id, "versions"]) => {
            let path = query("path").ok_or_else(|| bad_request("path"))?;
            json(&remote.versions_page(id, &path, query("before").as_deref())?)
        }
        ("GET", ["share"]) => {
            let path = query("path").ok_or_else(|| bad_request("path"))?;
            json(&remote.share_summary(&path)?)
        }
        ("POST", ["folders", id, "restore"]) => json(&remote.restore(id, &parse(&content)?)?),
        ("POST", ["folders", id, "pending"]) => empty(remote.pending(id, &parse(&content)?)),
        ("GET", ["share", "entries"]) => {
            let path = query("path").ok_or_else(|| bad_request("path"))?;
            json(&ShareEntries {
                entries: remote.share_entries(&path)?,
            })
        }
        ("GET", ["folders", id, "history"]) => {
            json(&remote.history(id, query("before").as_deref())?)
        }
        ("GET", ["folders", id, "history", change]) => {
            json(&remote.change(id, change, query("after").as_deref())?)
        }
        ("POST", ["folders", id, "history", change, "revert"]) => {
            json(&remote.revert_change(id, change, &parse(&content)?)?)
        }
        ("PUT", ["folders", id, "devices", "me"]) => {
            empty(remote.report_device(id, &parse(&content)?))
        }
        ("DELETE", ["folders", id, "devices", "me"]) => empty(remote.leave_folder(id)),
        _ => Err(RemoteError::NotFound),
    }
}

/// `GET` or `POST /folders/{id}/journal`.
fn journal(
    remote: &impl Remote,
    method: &str,
    target: &str,
    content: Vec<u8>,
) -> RemoteResult<JournalPart> {
    let url = reqwest::Url::parse(&format!("http://server{target}")).map_err(bad_request)?;
    let rest = url
        .path()
        .strip_prefix(api::APP_SETTINGS_BASE)
        .or_else(|| url.path().strip_prefix(api::BASE))
        .ok_or(RemoteError::NotFound)?;
    let parts: Vec<&str> = rest.trim_matches('/').split('/').collect();
    let value = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    let query = JournalQuery {
        path: value("path").ok_or_else(|| bad_request("path"))?,
        from: value("from")
            .and_then(|from| from.parse().ok())
            .ok_or_else(|| bad_request("from"))?,
        last: value("last").unwrap_or_default(),
    };
    match (method, parts.as_slice()) {
        ("GET", ["folders", id, "journal"]) => remote.journal(id, &query),
        ("POST", ["folders", id, "journal"]) => remote.append_journal(id, &query, content),
        _ => Err(RemoteError::NotFound),
    }
}

struct Request {
    method: String,
    target: String,
    device: String,
    protocol: String,
    body: Vec<u8>,
}

/// None when the client has closed the connection.
fn read_request(from: &mut BufReader<TcpStream>) -> io::Result<Option<Request>> {
    let mut line = String::new();
    if from.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Ok(None);
    };
    let mut request = Request {
        method: method.to_owned(),
        target: target.to_owned(),
        device: String::new(),
        protocol: String::new(),
        body: Vec::new(),
    };
    let mut length = 0u64;
    loop {
        let mut header = String::new();
        if from.read_line(&mut header)? == 0 {
            return Ok(None);
        }
        let Some((name, value)) = header.trim_end().split_once(':') else {
            if header.trim_end().is_empty() {
                break;
            }
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap_or(0);
        } else if name.eq_ignore_ascii_case(api::DEVICE_HEADER) {
            request.device = value.trim().to_owned();
        } else if name.eq_ignore_ascii_case(api::PROTOCOL_HEADER) {
            request.protocol = value.trim().to_owned();
        }
    }
    from.take(length).read_to_end(&mut request.body)?;
    Ok((request.body.len() as u64 == length).then_some(request))
}

fn serve(memory: &MemoryServer, app_settings: &MemoryServer, stream: TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    while let Some(request) = read_request(&mut reader)? {
        let served = if request.target.starts_with(api::APP_SETTINGS_BASE) {
            app_settings
        } else {
            memory
        };
        let remote = served.connect(&request.device);
        let mut headers = String::new();
        let (status, body) = if request.protocol != api::PROTOCOL_VERSION.to_string() {
            error(RemoteError::UpgradeRequired)
        } else if request.target.contains("/journal?") {
            match journal(&remote, &request.method, &request.target, request.body) {
                Ok(part) => {
                    headers = format!("{}: {}\r\n", api::JOURNAL_FROM_HEADER, part.from);
                    (200, part.bytes)
                }
                Err(e) => error(e),
            }
        } else {
            route(&remote, &request.method, &request.target, request.body).unwrap_or_else(error)
        };
        let head = format!(
            "HTTP/1.1 {status} -\r\ncontent-length: {}\r\n{headers}\r\n",
            body.len()
        );
        // in one write: a second one would wait for the client's delayed acknowledgement
        let mut response = head.into_bytes();
        response.extend_from_slice(&body);
        writer.write_all(&response)?;
    }
    Ok(())
}

impl HttpMemoryServer {
    pub fn new() -> Self {
        let memory = MemoryServer::new();
        // what the API of 「アプリの設定」 serves: one user's
        let app_settings = MemoryServer::new();
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let address = listener.local_addr().expect("address");
        let stop = Arc::new(AtomicBool::new(false));
        let thread = thread::spawn({
            let memory = memory.clone();
            let stop = stop.clone();
            move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (memory, app_settings) = (memory.clone(), app_settings.clone());
                    // ends when the client closes its connection
                    thread::spawn(move || {
                        let _ = serve(&memory, &app_settings, stream);
                    });
                }
            }
        });
        Self {
            memory,
            address,
            stop,
            thread: Some(thread),
        }
    }

    pub fn start() -> Arc<dyn TestServer> {
        Arc::new(Self::new())
    }

    /// A device of the folder whose app is of before the conditions; false: it is updated.
    pub fn set_outdated(&self, folder: &str, device: &str, outdated: bool) {
        self.memory.set_outdated(folder, device, outdated);
    }

    /// Whether it is a server of before it said the apps of 「アプリの設定」 whose files it takes.
    pub fn set_apps_unsaid(&self, folder: &str, unsaid: bool) {
        self.memory.set_apps_unsaid(folder, unsaid);
    }
}

impl Default for HttpMemoryServer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HttpMemoryServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // wakes the listener
        let _ = TcpStream::connect(self.address);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl TestServer for HttpMemoryServer {
    fn remote(&self, device: &str) -> Arc<dyn Remote> {
        let client = reqwest::blocking::Client::builder()
            // never through a proxy of the environment
            .no_proxy()
            .build()
            .expect("client");
        Arc::new(HttpRemote::new(&self.url(), device, client))
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    fn share_write(&self, folder: &str, path: &str, content: &[u8]) {
        self.memory.share_write(folder, path, content);
    }

    fn share_delete(&self, folder: &str, path: &str) {
        self.memory.share_delete(folder, path);
    }

    fn share_write_unnoticed(&self, folder: &str, path: &str, content: &[u8]) {
        self.memory.share_write_unnoticed(folder, path, content);
    }

    fn share_delete_unnoticed(&self, folder: &str, path: &str) {
        self.memory.share_delete_unnoticed(folder, path);
    }

    fn share_notice(&self, folder: &str) {
        self.memory.share_notice(folder);
    }

    fn age_history(&self, folder: &str, by_ms: i64) {
        self.memory.age_history(folder, by_ms);
    }

    fn snapshot(&self) -> Box<dyn Any> {
        self.memory.snapshot()
    }

    fn restore(&self, snapshot: Box<dyn Any>) {
        self.memory.restore(snapshot);
    }

    fn set_storage(&self, available: bool) {
        self.memory.set_storage(available);
    }
}
