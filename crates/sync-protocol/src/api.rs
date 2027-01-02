//! Requests and responses of `/pinohub/api/sync` (JSON, except the content itself). The endpoints
//! and the server's duties are in `development/sync.md`.

use serde::{Deserialize, Serialize};

use crate::{
    Change, ChangedFile, Conflict, Cursor, Entry, Failure, FolderInfo, FolderSettings, MassCounts,
    ShareEntry, Version,
};

pub const BASE: &str = "/pinohub/api/sync";
/// The same API for 「アプリの設定」 ([`crate::app_settings`]), which is each user's own: its files are not
/// on the share.
pub const APP_SETTINGS_BASE: &str = "/pinohub/api/sync/private";
/// The sending device's pinohub id.
pub const DEVICE_HEADER: &str = "x-pino-device";
/// The version of this protocol which the sender speaks: [`PROTOCOL_VERSION`].
pub const PROTOCOL_HEADER: &str = "x-pino-sync-protocol";
/// Raised when a change of the protocol would make an older side act wrongly. A new value of an
/// enum in a response is not such a change: it is read as `Unknown`.
pub const PROTOCOL_VERSION: u32 = 1;
/// Sent (`1`) by an app which knows the conditions of an exclude list. A sync folder whose list has
/// some ([`crate::exclude::has_conditions`]) is refused with `upgrade_required` to one which does
/// not send it: it would send and receive what is left out on it.
pub const CONDITIONS_HEADER: &str = "x-pino-sync-conditions";
/// The largest commit request the server has to accept. A part of a journal is no larger either.
pub const MAX_COMMIT_BYTES: usize = 32 * 1024 * 1024;
/// Where the bytes of the answer to [`JournalQuery`] begin in the journal.
pub const JOURNAL_FROM_HEADER: &str = "x-pino-journal-from";

/// `POST /folders/{id}/journal`: the body is lines which the server adds to the journal, those it lacks; the answer's
/// body is the journal from `from`, where the device had read it, with them. A journal of 「アプリの設定」
/// ([`crate::app_settings::JOURNALS`]) has no versions, conflicts or history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalQuery {
    pub path: String,
    pub from: u64,
    /// The hash of the line which ends at `from`: a journal which does not have it there (the server went back)
    /// is answered from the start ([`crate::lines::resume`]).
    #[serde(default)]
    pub last: String,
}
/// The push which tells devices that a sync folder changed: this `app`, [`Notice`] as `data`.
pub const PUSH_APP: &str = "pinohub";
/// How long the server keeps such a push for a device which is away.
pub const PUSH_TTL_SECONDS: u64 = 60;

/// The `data` of a push of the sync: `{ "type": "sync", "folder": "<id>" }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Notice {
    Sync {
        folder: String,
    },
    /// A kind which this version does not know: nothing to do.
    #[serde(other)]
    Unknown,
}

/// The `code` of an error body (`{ code, message }`).
pub mod code {
    /// 404: the sync folder is not registered.
    pub const FOLDER_NOT_FOUND: &str = "folder_not_found";
    /// 409: the folder is not on the share where it was.
    pub const FOLDER_MISSING: &str = "folder_missing";
    /// 409: registering a folder which holds, or is inside, a sync folder.
    pub const FOLDER_OVERLAP: &str = "folder_overlap";
    /// 409: what the request is based on is no longer current.
    pub const STALE: &str = "stale";
    /// 404: no such content, conflict or version.
    pub const NOT_FOUND: &str = "not_found";
    /// 422: the uploaded bytes do not have the hash.
    pub const HASH_MISMATCH: &str = "hash_mismatch";
    /// 503: the shared storage is not there (its marker is missing or differs).
    pub const STORAGE_UNAVAILABLE: &str = "storage_unavailable";
    /// 507: less free space than the server keeps.
    pub const INSUFFICIENT_STORAGE: &str = "insufficient_storage";
    /// 400.
    pub const BAD_REQUEST: &str = "bad_request";
    /// 426: the sender's [`super::PROTOCOL_HEADER`] is missing or is another version, or it lacks
    /// [`super::CONDITIONS_HEADER`] for a folder which needs it. Nothing is done.
    pub const UPGRADE_REQUIRED: &str = "upgrade_required";
    /// In a rejected operation: the path cannot be used.
    pub const INVALID_PATH: &str = "invalid_path";
    /// In a rejected operation: a name differing only by case is there.
    pub const NAME_TAKEN: &str = "name_taken";
    /// In a rejected operation: the folder's settings exclude the path.
    pub const EXCLUDED: &str = "excluded";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// `GET /folders`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderList {
    pub folders: Vec<FolderInfo>,
    /// The ids of the folders which were removed for all devices. A device which still has one
    /// stops synchronising it; an id which is in neither list says nothing of that.
    #[serde(default)]
    pub removed: Vec<String>,
}

/// `POST /folders` → [`FolderInfo`]. The folder is made on the share if it is not there, and what
/// is in it is indexed. A folder which is already registered is returned as it is.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFolder {
    pub path: String,
    #[serde(default)]
    pub settings: FolderSettings,
}

/// `PATCH /folders/{id}` → [`FolderInfo`]. `DELETE /folders/{id}` (204) unregisters the folder; its
/// files stay on the share.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFolder {
    pub settings: FolderSettings,
    /// The exclude list as it was read ([`crate::exclude::patterns`]): the settings are written
    /// only while the folder still has it, else `stale`, so that two devices which change the list
    /// at once lose no line. None: written as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Vec<String>>,
}

/// `GET /folders/{id}/changes`: the entries after `since`, oldest first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesQuery {
    pub since: u64,
    /// The newest position the device has seen, to check that the server still has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_nonce: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesResponse {
    pub folder: FolderInfo,
    /// The server does not have the device's position: the device forgets what it had in common
    /// with the server and starts again from 0. Nothing else is in such a response.
    pub reset: bool,
    pub changes: Vec<Entry>,
    /// The `since` of the next request.
    pub next: u64,
    pub more: bool,
    /// The server's newest position.
    pub head: Cursor,
}

/// `POST /folders/{id}/content/missing`: which of these the server does not have. The content itself
/// is `PUT /folders/{id}/content/{hash}` (204; the bytes, with their length) and
/// `GET /folders/{id}/content/{hash}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingRequest {
    pub hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingResponse {
    pub missing: Vec<String>,
}

/// The content an operation brings, uploaded before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewContent {
    pub hash: String,
    pub size: u64,
    pub executable: bool,
    /// None: the file's current ones stay, but for `executable` ([`crate::rules::written`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
    pub modified_ms: i64,
    /// How long before this request it was edited ([`crate::rules::edit_age`]). The server takes
    /// it from its own clock, so the devices' clocks do not matter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_age_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Op {
    /// A new or changed file. `base`: the version it replaces; None: no file is expected there.
    Put {
        path: String,
        content: NewContent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
    },
    Mkdir {
        path: String,
    },
    /// Removes a file, or a folder with nothing left in it.
    Delete {
        path: String,
        base: String,
    },
    /// Records content in the history of a path without making it current.
    Archive {
        path: String,
        content: NewContent,
    },
}

impl Op {
    pub fn path(&self) -> &str {
        match self {
            Op::Put { path, .. }
            | Op::Mkdir { path }
            | Op::Delete { path, .. }
            | Op::Archive { path, .. } => path,
        }
    }
}

/// `POST /folders/{id}/commit`. The operations are applied in their order, each by itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRequest {
    /// The device's name, for the history.
    pub device: String,
    pub ops: Vec<Op>,
    /// A person confirmed the large change these operations make.
    #[serde(default)]
    pub allow_mass_change: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "result",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum OpResult {
    /// The path is now as the operation says (also when it was already).
    Applied {
        entry: Entry,
    },
    /// The content is kept as a conflict; `current` stays.
    Conflict {
        current: Entry,
        conflict_id: String,
    },
    /// The content is kept in the history; `current` is newer (`latest` policy).
    Superseded {
        current: Entry,
    },
    /// Both sides had changed a list of lines ([`crate::app_settings::is_merged`]): `current` has the lines of both.
    /// The content which was sent is the version `kept`, on which later changes of the device are based until it has
    /// `current`.
    Merged {
        current: Entry,
        kept: String,
    },
    /// Not applied: the path is no longer as the operation expects.
    Stale {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<Entry>,
    },
    /// Recorded in the history ([`Op::Archive`]).
    Archived,
    MissingContent,
    Rejected {
        code: String,
        message: String,
    },
    /// Not applied: the server could not do it. The path is as it was, and the device tries
    /// again later. A device which does not know this result does the same.
    Failed {
        reason: Failure,
        /// For the logs, not for the screen.
        #[serde(default)]
        message: String,
    },
    /// A result which this version does not know: the path is compared again.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResponse {
    /// One per operation, in order. Empty when `refused`.
    pub results: Vec<OpResult>,
    /// Nothing was applied: the operations make a large change and `allowMassChange` was not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<MassCounts>,
    /// The server's newest position after the operations.
    pub head: Cursor,
}

/// `GET /folders/{id}/conflicts`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConflictList {
    pub conflicts: Vec<Conflict>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Keep the current content; the other stays in the history.
    Current,
    /// Make the conflict's content current.
    Conflict,
    /// Keep the current content and save the other beside it.
    Both,
}

/// `POST /folders/{id}/conflicts/{conflict}/resolve` (204).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveRequest {
    pub choice: Choice,
    /// The version of the current content the person saw; None: they saw it deleted. 409 `stale`
    /// if it changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_version: Option<String>,
}

/// `GET /folders/{id}/versions?path=&before=`: a page of the versions of a path, the newest first.
/// The server chooses the size of a page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionList {
    pub versions: Vec<Version>,
    /// The `before` of the request for the page of the older ones; None: there are no more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

// `GET /share?path=` answers [`crate::ShareSummary`] for a folder of the share, registered or
// not. It changes nothing.

/// `GET /share/entries?path=`: what a folder of the share holds (`path` empty: `public/`), the
/// folders first, each by name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareEntries {
    pub entries: Vec<ShareEntry>,
}

/// `GET /folders/{id}/history?before=`: a page of the history, the newest first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangeList {
    pub changes: Vec<Change>,
    /// The `before` of the request for the older ones; None: there are no more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// `GET /folders/{id}/history/{change}?after=`: one entry and a page of its files, by path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangeDetail {
    pub change: Change,
    pub files: Vec<ChangedFile>,
    /// The `after` of the request for the following files; None: there are no more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevertMode {
    /// Take the entry back: its files become as they were before it. Those changed since stay.
    Undo,
    /// The whole folder becomes as it was right after the entry.
    Point,
    /// One file of the entry becomes as it was before it, whatever happened since.
    File,
}

/// `POST /folders/{id}/history/{change}/revert` → [`RevertResponse`]. What it does is a new entry
/// of the history, so it can be undone too.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertRequest {
    pub mode: RevertMode,
    /// For [`RevertMode::File`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Only count: nothing is changed.
    #[serde(default)]
    pub preview: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertResponse {
    /// The files which were (for a preview: would be) put back.
    pub reverted: u64,
    /// Those left as they are because they changed since.
    pub skipped: u64,
    /// Those which could not be changed now (being written, or the server failed).
    pub failed: u64,
    /// Files which are (for a preview: would be) taken away, their content at no other path.
    #[serde(default)]
    pub removed: u64,
    /// Of one file: it changed again after the entry, and that goes too.
    #[serde(default)]
    pub later: u64,
}

/// `PUT /folders/{id}/devices/me` (204): how this device's folder stands. `DELETE` on the same
/// path (204): the device does not have the folder any more.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceReport {
    pub name: String,
    #[serde(default)]
    pub mobile: bool,
    /// The position up to which the device's folder has the server's changes.
    pub seq: u64,
    pub syncing: bool,
    pub paused: bool,
}

/// `POST /folders/{id}/restore` → [`Entry`]: makes an earlier version current.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreRequest {
    pub path: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingAction {
    /// Record the large change of the share.
    Apply,
    /// Put the share back as the index says.
    Restore,
}

/// `POST /folders/{id}/pending` (204): answers [`crate::FolderState::NeedsConfirm`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingRequest {
    pub action: PendingAction,
    pub token: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConflictPolicy, EntryKind, Failure, FolderState, Via};

    #[test]
    fn the_json_of_an_operation() {
        let op = Op::Put {
            path: "a.md".into(),
            content: NewContent {
                hash: "h".into(),
                size: 1,
                executable: false,
                mode: None,
                modified_ms: 2,
                edit_age_ms: Some(3),
            },
            base: None,
        };
        assert_eq!(
            serde_json::to_value(&op).unwrap(),
            serde_json::json!({ "op": "put", "path": "a.md", "content": {
                "hash": "h", "size": 1, "executable": false, "modifiedMs": 2, "editAgeMs": 3 } })
        );
        assert_eq!(
            serde_json::to_value(OpResult::MissingContent).unwrap(),
            serde_json::json!({ "result": "missing_content" })
        );
        assert_eq!(
            serde_json::to_value(Notice::Sync {
                folder: "f1".into()
            })
            .unwrap(),
            serde_json::json!({ "type": "sync", "folder": "f1" })
        );
    }

    #[test]
    fn a_response_with_unknown_values_is_still_read() {
        let response: ChangesResponse = serde_json::from_value(serde_json::json!({
            "folder": {
                "id": "f1", "path": "notes", "files": 1, "bytes": 1, "conflicts": 0,
                "settings": { "conflict": "ask_later", "excludes": [], "added": true },
                "status": { "state": "archived", "since": 1 },
            },
            "reset": false,
            "changes": [{
                "path": "a", "kind": "symlink", "version": "1", "seq": 1, "atMs": 0,
                "author": { "device": "", "user": "", "via": "restore_job" },
            }],
            "next": 1,
            "more": false,
            "head": { "seq": 1, "nonce": "n" },
        }))
        .unwrap();
        assert_eq!(response.folder.settings.conflict, ConflictPolicy::Unknown);
        assert_eq!(response.folder.status, FolderState::Unknown);
        assert_eq!(response.changes[0].kind, EntryKind::Unknown);
        assert_eq!(response.changes[0].author.via, Via::Unknown);

        let result: OpResult =
            serde_json::from_value(serde_json::json!({ "result": "later", "at": 1 })).unwrap();
        assert_eq!(result, OpResult::Unknown);
        let result: OpResult = serde_json::from_value(
            serde_json::json!({ "result": "failed", "reason": "quota", "at": 1 }),
        )
        .unwrap();
        assert_eq!(
            result,
            OpResult::Failed {
                reason: Failure::Other,
                message: String::new()
            }
        );
        assert_eq!(
            serde_json::to_value(Failure::NoSpace).unwrap(),
            serde_json::json!("no_space")
        );
        let notice: Notice =
            serde_json::from_value(serde_json::json!({ "type": "other" })).unwrap();
        assert_eq!(notice, Notice::Unknown);
    }
}
