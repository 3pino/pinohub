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
    /// The device's name ("kaz-win10"), empty for the share. Only shown.
    pub device: String,
    /// The device's Pinohub id, which tells it from the others. Empty for the share, for what was recorded
    /// without it, and from an older server.
    #[serde(default)]
    pub device_id: String,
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
    /// Patterns in gitignore syntax, besides the defaults, when `ignore` is not set. With
    /// `ignore`, the server keeps here its patterns which are not defaults, for an app which does
    /// not know `ignore`.
    #[serde(default)]
    pub excludes: Vec<String>,
    /// What is not synchronised on any device, once a person has edited the list
    /// ([`crate::exclude::patterns`]). In a request, None leaves the list as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore: Option<Vec<String>>,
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
    /// The devices which have the folder.
    #[serde(default)]
    pub devices: Vec<Device>,
    /// The server knows the conditions of an exclude list: only then is a list with conditions
    /// written to it.
    #[serde(default)]
    pub conditions: bool,
    /// 「アプリの設定」: the apps whose files the server takes. Empty: it is of before it said so, and takes those of
    /// [`crate::app_settings::FIRST_APPS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
}

/// How a device's folder stands to the server's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum DeviceStatus {
    Latest,
    Syncing,
    /// It does not have all of the server's changes.
    Behind,
    Paused,
    #[default]
    Unknown,
}

impl From<String> for DeviceStatus {
    fn from(name: String) -> Self {
        match name.as_str() {
            "latest" => Self::Latest,
            "syncing" => Self::Syncing,
            "behind" => Self::Behind,
            "paused" => Self::Paused,
            _ => Self::Unknown,
        }
    }
}

/// A device which has a sync folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// The pinohub id.
    pub id: String,
    pub name: String,
    /// A phone or a tablet, for the screen's icon.
    #[serde(default)]
    pub mobile: bool,
    pub status: DeviceStatus,
    /// The files changed on the server which it does not have yet.
    pub pending: u64,
    /// When it was last the same as the server (Unix ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_ms: Option<i64>,
    /// Its app is of before the conditions: a folder with them is refused to it.
    #[serde(default)]
    pub outdated: bool,
}

/// What one entry of the history is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum ChangeKind {
    /// A device sent its changes.
    Sync,
    /// What was written to the share was read.
    Share,
    /// A conflict was chosen.
    Resolve,
    /// An earlier version of a file was made current.
    Version,
    /// One entry was taken back.
    Undo,
    /// The folder was put back to how it was right after an entry.
    Point,
    /// One file was put back to how it was before an entry.
    File,
    Unknown,
}

impl ChangeKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Share => "share",
            Self::Resolve => "resolve",
            Self::Version => "version",
            Self::Undo => "undo",
            Self::Point => "point",
            Self::File => "file",
            Self::Unknown => "unknown",
        }
    }
}

impl From<String> for ChangeKind {
    fn from(name: String) -> Self {
        match name.as_str() {
            "sync" => Self::Sync,
            "share" => Self::Share,
            "resolve" => Self::Resolve,
            "version" => Self::Version,
            "undo" => Self::Undo,
            "point" => Self::Point,
            "file" => Self::File,
            _ => Self::Unknown,
        }
    }
}

/// The files of one entry of the history, by what happened to them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeCounts {
    pub added: u64,
    pub changed: u64,
    pub deleted: u64,
    pub moved: u64,
}

/// One entry of a sync folder's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub id: String,
    pub kind: ChangeKind,
    pub author: Author,
    /// When it was last added to (Unix ms).
    pub at_ms: i64,
    pub counts: ChangeCounts,
    /// The first of its paths, and how many it has.
    pub path: String,
    pub files: u64,
    /// For an undo and for putting back: when the entry which it took back was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_ms: Option<i64>,
    /// Changes made after it are in no entry (an older server ran for a while): the folder cannot
    /// be put back to right after it.
    #[serde(default)]
    pub gap_after: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum FileAction {
    Added,
    Changed,
    Deleted,
    Moved,
    Unknown,
}

impl From<String> for FileAction {
    fn from(name: String) -> Self {
        match name.as_str() {
            "added" => Self::Added,
            "changed" => Self::Changed,
            "deleted" => Self::Deleted,
            "moved" => Self::Moved,
            _ => Self::Unknown,
        }
    }
}

/// What one entry of the history did to one path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub action: FileAction,
    /// A folder which holds none of the other paths.
    #[serde(default)]
    pub dir: bool,
    /// The old path of a move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The content before and after, to compare. None: no file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Content>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Content>,
}

/// A file or folder of the share, for choosing where a sync folder is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareEntry {
    pub name: String,
    pub dir: bool,
    /// 0 for a folder.
    pub size: u64,
    pub modified_ms: i64,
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
