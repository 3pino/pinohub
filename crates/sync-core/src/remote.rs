//! The server as the engine sees it. [`crate::HttpRemote`] talks to the real one; tests put an
//! in-memory one in its place.

use std::fmt;
use std::io::{Read, Write};

use pinohub_sync_protocol::api::{
    ChangesQuery, ChangesResponse, CommitRequest, CommitResponse, CreateFolder, PendingRequest,
    ResolveRequest, RestoreRequest, UpdateFolder, VersionList,
};
use pinohub_sync_protocol::{Conflict, Entry, FolderInfo, ShareSummary, Version};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteError {
    /// No answer: not connected, or it broke off.
    Offline(String),
    /// The server's shared storage is not there.
    Unavailable(String),
    /// The sync folder is not registered.
    FolderNotFound,
    /// The folder is not on the share where it was.
    FolderMissing,
    InsufficientStorage,
    /// The uploaded bytes did not have the hash: the file changed while it was sent.
    HashMismatch,
    /// No such content, conflict or version.
    NotFound,
    /// What the request is based on is no longer current.
    Stale,
    /// The server speaks another version of the protocol.
    UpgradeRequired,
    Api {
        status: u16,
        code: String,
        message: String,
    },
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RemoteError::Offline(e) => write!(f, "cannot reach the server: {e}"),
            RemoteError::Unavailable(e) => write!(f, "the shared storage is unavailable: {e}"),
            RemoteError::FolderNotFound => f.write_str("the sync folder is not registered"),
            RemoteError::FolderMissing => f.write_str("the folder is missing on the share"),
            RemoteError::InsufficientStorage => f.write_str("the server is out of space"),
            RemoteError::HashMismatch => f.write_str("the content changed while it was sent"),
            RemoteError::NotFound => f.write_str("not found on the server"),
            RemoteError::Stale => f.write_str("changed on the server"),
            RemoteError::UpgradeRequired => {
                f.write_str("the server speaks another version of the protocol")
            }
            RemoteError::Api {
                status,
                code,
                message,
            } => write!(f, "server error {status} {code}: {message}"),
        }
    }
}

impl std::error::Error for RemoteError {}

pub type RemoteResult<T> = Result<T, RemoteError>;

/// The server's API (`development/sync.md`). `folder` is a sync folder's id.
pub trait Remote: Send + Sync {
    fn folders(&self) -> RemoteResult<Vec<FolderInfo>>;
    fn create_folder(&self, request: &CreateFolder) -> RemoteResult<FolderInfo>;
    fn update_folder(&self, folder: &str, request: &UpdateFolder) -> RemoteResult<FolderInfo>;
    fn delete_folder(&self, folder: &str) -> RemoteResult<()>;
    fn changes(&self, folder: &str, query: &ChangesQuery) -> RemoteResult<ChangesResponse>;
    /// Which of the contents the server does not have.
    fn missing_content(&self, folder: &str, hashes: &[String]) -> RemoteResult<Vec<String>>;
    fn upload(
        &self,
        folder: &str,
        hash: &str,
        size: u64,
        content: Box<dyn Read + Send>,
    ) -> RemoteResult<()>;
    fn download(&self, folder: &str, hash: &str, into: &mut dyn Write) -> RemoteResult<()>;
    fn commit(&self, folder: &str, request: &CommitRequest) -> RemoteResult<CommitResponse>;
    fn conflicts(&self, folder: &str) -> RemoteResult<Vec<Conflict>>;
    fn resolve(&self, folder: &str, conflict: &str, request: &ResolveRequest) -> RemoteResult<()>;
    /// Every version of a path, the newest first.
    fn versions(&self, folder: &str, path: &str) -> RemoteResult<Vec<Version>>;
    /// One page of [`Remote::versions`]. `before`: the `next` of the page of the newer ones.
    fn versions_page(
        &self,
        folder: &str,
        path: &str,
        before: Option<&str>,
    ) -> RemoteResult<VersionList> {
        let versions = match before {
            None => self.versions(folder, path)?,
            Some(_) => Vec::new(),
        };
        Ok(VersionList {
            versions,
            next: None,
        })
    }
    fn restore(&self, folder: &str, request: &RestoreRequest) -> RemoteResult<Entry>;
    /// Answers the server's own waiting large change.
    fn pending(&self, folder: &str, request: &PendingRequest) -> RemoteResult<()>;
    /// What a folder of the share holds, without registering it. `path`: relative to `public/`.
    fn share_summary(&self, _path: &str) -> RemoteResult<ShareSummary> {
        Err(RemoteError::NotFound)
    }
}
