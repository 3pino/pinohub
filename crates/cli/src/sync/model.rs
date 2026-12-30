//! What the running Pinohub answers, as far as it is shown here: the values of its screen
//! (app/src-tauri/src/sync/host.rs and view.rs).

use pinohub_sync_ipc::protocol::{ChangeCounts, ChangeKind, ChangedFile, Device};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Listed {
    pub view: View,
    pub server: Option<Server>,
}

#[derive(Debug, Deserialize)]
pub struct View {
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub unreadable: bool,
}

/// A folder of this device.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub path: String,
    pub root: String,
    pub state: String,
    pub paused: bool,
    pub conflicts: u64,
    pub problems: u64,
    pub confirm: Option<Confirm>,
    pub policy: Option<String>,
    pub last_synced_ms: Option<i64>,
    pub watch_failed: bool,
    pub app_settings: bool,
    pub outdated: Vec<String>,
}

/// A large change which waits.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Confirm {
    pub token: String,
    pub source: String,
    pub deleted: u64,
    pub changed: u64,
    pub added: u64,
    pub rolled_back: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub state: String,
    pub me: String,
    pub folders: Vec<ServerFolder>,
    pub app_settings: Option<AppSettingsServer>,
}

#[derive(Debug, Deserialize)]
pub struct AppSettingsServer {
    pub folder: Option<ServerFolder>,
}

/// A sync folder of the server.
#[derive(Debug, Clone, Deserialize)]
pub struct ServerFolder {
    pub id: String,
    pub name: String,
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    pub devices: Vec<Device>,
}

/// What adding a folder would do.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub exists: bool,
    pub local_files: u64,
    pub local_bytes: u64,
    pub remote_known: bool,
    pub remote_files: u64,
    pub remote_bytes: u64,
    pub different: u64,
    pub different_paths: Vec<String>,
    pub local_only: u64,
    pub remote_only: u64,
    pub local_only_bytes: u64,
    pub remote_only_bytes: u64,
    pub unsyncable: u64,
    pub excluded: u64,
    pub tools: Vec<String>,
    pub all: Option<Vec<String>>,
    pub here: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsCheck {
    pub exists: bool,
    pub upload: u64,
    pub download: u64,
    pub different_paths: Vec<String>,
    pub outdated: Vec<String>,
    pub tools: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Excluded {
    pub files: u64,
}

#[derive(Debug, Deserialize)]
pub struct ExcludeLists {
    pub list: Vec<String>,
    /// The other devices which a condition in the list stops.
    pub outdated: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Problem {
    pub path: String,
    pub kind: String,
}

#[derive(Debug, Deserialize)]
pub struct Affected {
    pub path: String,
    pub deleted: bool,
}

/// Who made a content.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Who {
    /// Empty: a write to the share.
    pub device: String,
    pub this_device: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub id: String,
    pub path: String,
    pub at_ms: i64,
    #[serde(flatten)]
    pub who: Who,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictSide {
    #[serde(flatten)]
    pub who: Who,
    pub time_ms: i64,
    pub size: u64,
    /// None: not a small text.
    pub text: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDetail {
    pub id: String,
    pub path: String,
    pub kept: ConflictSide,
    /// None: deleted.
    pub current: Option<ConflictSide>,
    pub current_version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub kind: ChangeKind,
    #[serde(flatten)]
    pub who: Who,
    pub at_ms: i64,
    pub counts: ChangeCounts,
    pub path: String,
    pub files: u64,
    pub target_ms: Option<i64>,
    #[serde(default)]
    pub gap_after: bool,
}

#[derive(Debug, Deserialize)]
pub struct History {
    pub changes: Vec<Entry>,
    pub next: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EntryFiles {
    pub change: Entry,
    pub files: Vec<ChangedFile>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Compare {
    Text {
        before: Option<String>,
        after: Option<String>,
    },
    Image {},
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedFile {
    pub path: String,
    pub at_ms: i64,
    pub deleted: bool,
    #[serde(flatten)]
    pub who: Who,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub version: String,
    pub at_ms: i64,
    #[serde(flatten)]
    pub who: Who,
    /// None: the deletion.
    pub size: Option<u64>,
    pub current: bool,
}

#[derive(Debug, Deserialize)]
pub struct Versions {
    pub versions: Vec<Version>,
    pub next: Option<String>,
}
