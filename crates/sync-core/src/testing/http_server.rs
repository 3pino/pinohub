//! [`MemoryServer`] over HTTP, with the paths and errors of the real server, so that
//! [`HttpRemote`] and the JSON of the protocol are exercised.

use std::any::Any;
use std::io::Read;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use pinohub_sync_protocol::api::{
    self, code, ChangesQuery, ConflictList, ErrorBody, FolderList, MissingRequest, MissingResponse,
    VersionList,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tiny_http::{Method, Response, Server};

use super::memory::MemoryServer;
use super::TestServer;
use crate::remote::{Remote, RemoteError, RemoteResult};
use crate::HttpRemote;

pub struct HttpMemoryServer {
    memory: MemoryServer,
    server: Arc<Server>,
    url: String,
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
    method: &Method,
    url: &str,
    content: Vec<u8>,
) -> RemoteResult<(u16, Vec<u8>)> {
    let url = reqwest::Url::parse(&format!("http://server{url}")).map_err(bad_request)?;
    let rest = url
        .path()
        .strip_prefix(api::BASE)
        .ok_or(RemoteError::NotFound)?;
    let parts: Vec<&str> = rest.trim_matches('/').split('/').collect();
    let query = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    match (method, parts.as_slice()) {
        (Method::Get, ["folders"]) => json(&FolderList {
            folders: remote.folders()?,
        }),
        (Method::Post, ["folders"]) => json(&remote.create_folder(&parse(&content)?)?),
        (Method::Patch, ["folders", id]) => json(&remote.update_folder(id, &parse(&content)?)?),
        (Method::Delete, ["folders", id]) => empty(remote.delete_folder(id)),
        (Method::Get, ["folders", id, "changes"]) => {
            let number = |name: &str| query(name).and_then(|v| v.parse::<u64>().ok());
            let changes = ChangesQuery {
                since: number("since").ok_or_else(|| bad_request("since"))?,
                head_seq: number("headSeq"),
                head_nonce: query("headNonce"),
            };
            json(&remote.changes(id, &changes)?)
        }
        (Method::Post, ["folders", id, "content", "missing"]) => {
            let request: MissingRequest = parse(&content)?;
            json(&MissingResponse {
                missing: remote.missing_content(id, &request.hashes)?,
            })
        }
        (Method::Put, ["folders", id, "content", hash]) => {
            let size = content.len() as u64;
            empty(remote.upload(id, hash, size, Box::new(std::io::Cursor::new(content))))
        }
        (Method::Get, ["folders", id, "content", hash]) => {
            let mut bytes = Vec::new();
            remote.download(id, hash, &mut bytes)?;
            Ok((200, bytes))
        }
        (Method::Post, ["folders", id, "commit"]) => json(&remote.commit(id, &parse(&content)?)?),
        (Method::Get, ["folders", id, "conflicts"]) => json(&ConflictList {
            conflicts: remote.conflicts(id)?,
        }),
        (Method::Post, ["folders", id, "conflicts", conflict, "resolve"]) => {
            empty(remote.resolve(id, conflict, &parse(&content)?))
        }
        (Method::Get, ["folders", id, "versions"]) => {
            let path = query("path").ok_or_else(|| bad_request("path"))?;
            json(&VersionList {
                versions: remote.versions(id, &path)?,
            })
        }
        (Method::Post, ["folders", id, "restore"]) => json(&remote.restore(id, &parse(&content)?)?),
        (Method::Post, ["folders", id, "pending"]) => empty(remote.pending(id, &parse(&content)?)),
        _ => Err(RemoteError::NotFound),
    }
}

impl HttpMemoryServer {
    pub fn new() -> Self {
        let memory = MemoryServer::new();
        let server = Arc::new(Server::http("127.0.0.1:0").expect("listen"));
        let address = server.server_addr().to_ip().expect("address");
        let thread = thread::spawn({
            let (memory, server) = (memory.clone(), server.clone());
            move || {
                for mut request in server.incoming_requests() {
                    let device = request
                        .headers()
                        .iter()
                        .find(|h| h.field.equiv(api::DEVICE_HEADER))
                        .map(|h| h.value.as_str().to_owned())
                        .unwrap_or_default();
                    let mut content = Vec::new();
                    let read = request.as_reader().read_to_end(&mut content);
                    let (status, body) = match read {
                        Ok(_) => route(
                            &memory.connect(&device),
                            request.method(),
                            request.url(),
                            content,
                        )
                        .unwrap_or_else(error),
                        Err(e) => error(bad_request(e)),
                    };
                    let _ = request.respond(Response::from_data(body).with_status_code(status));
                }
            }
        });
        Self {
            memory,
            server,
            url: format!("http://{address}"),
            thread: Some(thread),
        }
    }

    pub fn start() -> Arc<dyn TestServer> {
        Arc::new(Self::new())
    }
}

impl Default for HttpMemoryServer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HttpMemoryServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl TestServer for HttpMemoryServer {
    fn remote(&self, device: &str) -> Arc<dyn Remote> {
        let client = reqwest::blocking::Client::new();
        Arc::new(HttpRemote::new(&self.url, device, client))
    }

    fn url(&self) -> Option<String> {
        Some(self.url.clone())
    }

    fn share_write(&self, folder: &str, path: &str, content: &[u8]) {
        self.memory.share_write(folder, path, content);
    }

    fn share_delete(&self, folder: &str, path: &str) {
        self.memory.share_delete(folder, path);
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
