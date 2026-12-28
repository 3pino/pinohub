//! The server as the engine sees it. [`crate::HttpRemote`] talks to the real one; tests put an
//! in-memory one in its place.

use std::fmt;
use std::io::{Read, Write};

use pinohub_sync_protocol::api::{
    ChangeDetail, ChangeList, ChangesQuery, ChangesResponse, CommitRequest, CommitResponse,
    CreateFolder, DeviceReport, JournalQuery, PendingRequest, ResolveRequest, RestoreRequest,
    RevertRequest, RevertResponse, UpdateFolder, VersionList,
};
use pinohub_sync_protocol::{Conflict, Entry, FolderInfo, ShareEntry, ShareSummary, Version};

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

/// What the server answers for a journal ([`JournalQuery`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalPart {
    /// Where `bytes` begin in the journal: the query's `from`, or 0 when the journal does not hold what was read.
    pub from: u64,
    pub bytes: Vec<u8>,
}

/// The server's API (`development/sync.md`). `folder` is a sync folder's id.
pub trait Remote: Send + Sync {
    fn folders(&self) -> RemoteResult<Vec<FolderInfo>>;
    /// The ids of the folders which were removed for all devices. An older server names none.
    fn removed_folders(&self) -> RemoteResult<Vec<String>> {
        Ok(Vec::new())
    }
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
    /// A journal from where it was read.
    fn journal(&self, folder: &str, query: &JournalQuery) -> RemoteResult<JournalPart>;
    /// Adds the lines which the journal lacks, and answers as [`Remote::journal`] does, with them.
    fn append_journal(
        &self,
        folder: &str,
        query: &JournalQuery,
        lines: Vec<u8>,
    ) -> RemoteResult<JournalPart>;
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
    fn share_summary(&self, path: &str) -> RemoteResult<ShareSummary>;
    /// The files and folders in a folder of the share. `path`: relative to `public/`, or empty.
    fn share_entries(&self, path: &str) -> RemoteResult<Vec<ShareEntry>>;
    /// A page of the history, the newest first. `before`: the `next` of the page before.
    fn history(&self, folder: &str, before: Option<&str>) -> RemoteResult<ChangeList>;
    /// One entry of the history and a page of its files. `after`: the `next` of the page before.
    fn change(&self, folder: &str, change: &str, after: Option<&str>)
        -> RemoteResult<ChangeDetail>;
    /// Takes an entry of the history back, or one file of it, or the folder to right after it.
    fn revert_change(
        &self,
        folder: &str,
        change: &str,
        request: &RevertRequest,
    ) -> RemoteResult<RevertResponse>;
    /// How this device's folder stands.
    fn report_device(&self, folder: &str, report: &DeviceReport) -> RemoteResult<()>;
    /// This device does not have the folder any more.
    fn leave_folder(&self, folder: &str) -> RemoteResult<()>;
    /// This device's id, as the server records it ([`Author::device_id`](crate::protocol::Author::device_id)).
    fn device_id(&self) -> String;
}
