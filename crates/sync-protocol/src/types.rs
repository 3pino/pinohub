//! What the server and the devices say about folders, files, conflicts and versions.
//!
//! Each enum which a response holds has `Unknown`, for a value of a later version: the response is
//! still read, and what is not understood is left alone.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum EntryKind {
    File,
    Dir,
    Deleted,
    /// The path is not synchronised.
    Unknown,
}

impl From<String> for EntryKind {
    fn from(name: String) -> Self {
        match name.as_str() {
            "file" => Self::File,
            "dir" => Self::Dir,
            "deleted" => Self::Deleted,
            _ => Self::Unknown,
        }
    }
}

/// Where a change came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum Via {
    /// The sync API, from a device.
    Device,
    /// A write to the share (SMB, or another app of the server).
    Share,
    Unknown,
}

impl From<String> for Via {
    fn from(name: String) -> Self {
        match name.as_str() {
            "device" => Self::Device,
            "share" => Self::Share,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    /// The device's name ("NucBox"), empty for the share.
    pub device: String,
    /// The Tailscale login, empty for the share.
    pub user: String,
    pub via: Via,
}

/// The content of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Content {
    pub hash: String,
    pub size: u64,
    /// The execute permission (Windows keeps the value as it is).
    pub executable: bool,
    /// The file's modification time (Unix ms), copied to the devices with the content.
    pub modified_ms: i64,
    /// When it was edited, in the server's time, if that is known. For the `latest` policy only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_ms: Option<i64>,
}

/// The newest state of one path. A deleted path keeps an entry (a deletion record).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub path: String,
    pub kind: EntryKind,
    /// For files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
    /// Names this state of the path. An operation says which one it is based on.
    pub version: String,
    /// The position in the folder's change list.
    pub seq: u64,
    /// When the server recorded it (Unix ms).
    pub at_ms: i64,
    pub author: Author,
}

impl Entry {
    pub fn is_live(&self) -> bool {
        self.kind != EntryKind::Deleted
    }
}

/// A position in a folder's change list. The nonce is random for each `seq`, so that a device sees
/// that the server's database went back to an older copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub seq: u64,
    pub nonce: String,
}

/// What happens when two sides changed one file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum ConflictPolicy {
    /// Keep the later one aside, for a person to choose.
    #[default]
    Manual,
    /// The one edited later becomes current; the other stays in the history.
    Latest,
    /// Decided as [`ConflictPolicy::Manual`]. The server refuses it in a request.
    Unknown,
}

impl From<String> for ConflictPolicy {
    fn from(name: String) -> Self {
        match name.as_str() {
            "manual" => Self::Manual,
            "latest" => Self::Latest,
            _ => Self::Unknown,
        }
    }
}

/// A sync folder's settings, the same for every device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSettings {
    #[serde(default)]
    pub conflict: ConflictPolicy,
    /// Patterns in gitignore syntax, besides the defaults.
    #[serde(default)]
    pub excludes: Vec<String>,
}

/// Why the server could not do what was asked for one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum Failure {
    /// Not enough space on the server.
    NoSpace,
    /// The server is not permitted to write there.
    Permission,
    /// Anything else, and a reason of a later version.
    Other,
}

impl From<String> for Failure {
    fn from(name: String) -> Self {
        match name.as_str() {
            "no_space" => Self::NoSpace,
            "permission" => Self::Permission,
            _ => Self::Other,
        }
    }
}

/// What a folder of the share holds, without it being registered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareSummary {
    /// Whether the folder is on the share.
    pub exists: bool,
    /// The files which would be synchronised (not those excluded by default, nor those with
    /// names which cannot be used), and their size.
    pub files: u64,
    pub bytes: u64,
    /// The sync folder of this path, when it is registered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<FolderInfo>,
}

/// The numbers of a large change which waits for a person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MassCounts {
    pub deleted: u64,
    pub changed: u64,
    /// The synchronised files before the change.
    pub total: u64,
    /// Of a change of the share: the new files which are part of it, and which "undo" takes off
    /// the share again. Not counted elsewhere: a device's "undo" takes no new file away.
    #[serde(default)]
    pub added: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum FolderState {
    #[default]
    Ok,
    /// The folder is not on the share where it was (renamed, moved or removed there).
    Missing,
    /// The server saw a large change on the share and waits before recording it.
    NeedsConfirm { counts: MassCounts, token: String },
    /// Nothing of the folder is synchronised.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderInfo {
    pub id: String,
    /// Relative to `public/`.
    pub path: String,
    pub settings: FolderSettings,
    pub status: FolderState,
    pub files: u64,
    pub bytes: u64,
    /// Open conflicts.
    pub conflicts: u64,
}

/// Content which did not become current, waiting for a person to choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub id: String,
    pub path: String,
    pub content: Content,
    pub author: Author,
    pub at_ms: i64,
    /// The current state of the path, to choose against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<Entry>,
}

/// One state a path had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub version: String,
    /// None: the deletion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
    pub at_ms: i64,
    pub author: Author,
    pub current: bool,
}
