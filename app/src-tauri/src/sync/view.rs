//! What the screen, the tray, `3pino-works sync` and the diagnostic log are told of the sync folders.

use std::path::Path;

use pinohub_sync_core::protocol::{Author, ConflictPolicy, Failure, FolderInfo, Via};
use pinohub_sync_core::{Direction, Hold, MassChange, Problem, ProblemKind, Status};
use serde::Serialize;

use super::store::Record;

/// What 「アプリの設定」 is called wherever a folder is named.
const APP_SETTINGS_NAME: &str = "アプリの設定";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    UpToDate,
    Syncing,
    /// It was switched off or is being removed, and the running cycle has not ended.
    Pausing,
    Paused,
    /// An 「元に戻す」 is not complete.
    Reverting,
    /// A change waits for a person.
    Confirm,
    Offline,
    NoServer,
    LocalMissing,
    RemoteMissing,
    /// The folder is not on the server which is set now, and it was added to another.
    ServerChanged,
    DiskFull,
    UpdateRequired,
    Unsupported,
    Failed,
    Removing,
    /// Android: the access to all files is not granted.
    NoAccess,
    /// Android: on a metered network, and the sync is not to use one.
    Waiting,
}

impl State {
    /// Nothing is synchronised until a person does something.
    pub fn stopped(self) -> bool {
        matches!(
            self,
            State::LocalMissing
                | State::RemoteMissing
                | State::ServerChanged
                | State::DiskFull
                | State::UpdateRequired
                | State::Unsupported
                | State::Failed
                | State::NoAccess
        )
    }
}

/// What one folder's runner has said.
#[derive(Default)]
pub(crate) struct Live {
    /// None: no cycle has ended yet.
    pub status: Option<Status>,
    pub conflicts: u64,
    pub problems: Vec<Problem>,
    /// A cycle is changing files.
    pub running: bool,
    /// The files sent or received by the cycle which is running.
    pub transferred: u32,
    /// The engine has not yet taken that it is to stop.
    pub pausing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Confirm {
    pub token: String,
    /// Whose files changed: `this` (device), `server` (what arrives), `share`.
    pub source: &'static str,
    pub deleted: u64,
    pub changed: u64,
    /// New files of a change of the share, which 「元に戻す」 takes off the share.
    pub added: u64,
    /// The server is in an earlier state than this device has seen.
    pub rolled_back: bool,
}

impl From<&MassChange> for Confirm {
    fn from(change: &MassChange) -> Self {
        Self {
            token: change.token.clone(),
            source: match change.direction {
                Direction::Outgoing => "this",
                Direction::Incoming => "server",
                Direction::Share => "share",
            },
            deleted: change.counts.deleted,
            changed: change.counts.changed,
            added: change.counts.added,
            rolled_back: change.rolled_back,
        }
    }
}

/// Who made a content, as the screen names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Who {
    /// Empty: a write to the share.
    pub device: String,
    pub this_device: bool,
}

/// This device, as authors are compared with it.
pub(crate) struct Me {
    /// Its Pinohub id (a name says nothing about which device it was).
    pub id: String,
    pub name: String,
}

/// An author without an id, as a server of before the ids gives it, is told by the name.
pub(crate) fn who(author: &Author, me: &Me) -> Who {
    let share = author.via == Via::Share;
    let mine = if author.device_id.is_empty() {
        author.device == me.name
    } else {
        author.device_id == me.id
    };
    Who {
        this_device: !share && mine,
        device: if share {
            String::new()
        } else {
            author.device.clone()
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FolderView {
    pub id: String,
    pub name: String,
    /// Relative to `public/`.
    pub path: String,
    /// The folder on this device, as it is shown.
    pub root: String,
    pub state: State,
    pub paused: bool,
    /// It was asked to be removed.
    pub removing: bool,
    pub conflicts: u64,
    pub problems: usize,
    pub transferred: u32,
    pub confirm: Option<Confirm>,
    /// `manual` or `latest`; None until the server has said.
    pub policy: Option<ConflictPolicy>,
    pub last_synced_ms: Option<i64>,
    /// Local changes are not watched (they wait for the interval).
    pub watch_failed: bool,
    /// It is 「アプリの設定」, which stays: it has no way to be removed here.
    pub app_settings: bool,
    /// Of it: the apps whose settings are not synchronised here as their version is an older one.
    pub outdated: Vec<&'static str>,
}

impl FolderView {
    /// How many things of this folder want the user: the navigation bar's number.
    pub fn attention(&self) -> u64 {
        if self.removing {
            return 0;
        }
        let waiting = self.confirm.is_some() && !self.paused;
        // the missing permission has its own mark, on the settings' tab
        let stopped = self.state.stopped() && self.state != State::NoAccess;
        self.conflicts + u64::from(waiting) + u64::from(stopped)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SyncView {
    pub folders: Vec<FolderView>,
    pub attention: u64,
    /// The list of this device's folders cannot be read.
    pub unreadable: bool,
}

pub(crate) fn state_of(record: &Record, live: &Live, unsupported: bool, server_url: &str) -> State {
    if record.removing || record.paused {
        return match (live.pausing, record.removing) {
            (true, _) => State::Pausing,
            (false, true) => State::Removing,
            (false, false) => State::Paused,
        };
    }
    let state = running_state(record, live, unsupported, server_url);
    // Until an 「元に戻す」 is complete, the files are not to be taken for brought back
    if record.reverting && !state.stopped() && state != State::Confirm {
        return State::Reverting;
    }
    state
}

fn running_state(record: &Record, live: &Live, unsupported: bool, server_url: &str) -> State {
    if server_url.is_empty() {
        return State::NoServer;
    }
    if live.running {
        return State::Syncing;
    }
    match &live.status {
        None => State::Syncing,
        Some(Status::UpToDate) => State::UpToDate,
        // Paused: resumed, and the next cycle has not ended yet. Interrupted: the next one goes on.
        Some(Status::Syncing | Status::Paused | Status::Interrupted) => State::Syncing,
        Some(Status::NeedsConfirm(_)) => State::Confirm,
        Some(Status::Offline(_)) => State::Offline,
        Some(Status::FolderMissing | Status::Held(Hold::Absent)) => State::LocalMissing,
        Some(Status::RemoteFolderMissing) if record.server != server_url => State::ServerChanged,
        Some(Status::RemoteFolderMissing) => State::RemoteMissing,
        Some(Status::DiskFull) => State::DiskFull,
        Some(Status::UpgradeRequired) => State::UpdateRequired,
        Some(Status::Held(Hold::NoAccess)) => State::NoAccess,
        Some(Status::Held(Hold::Waiting)) => State::Waiting,
        Some(Status::Failed(_)) if unsupported => State::Unsupported,
        Some(Status::Failed(_)) => State::Failed,
    }
}

/// `~/notes` for a folder of the home folder (not on Windows, which does not write it so).
/// Android's home is the shared storage, whose folders are named from it (`Documents/notes`).
pub(crate) fn shown_root(root: &Path, home: Option<&Path>) -> String {
    if !cfg!(windows) {
        if let Some(rest) = home.and_then(|home| root.strip_prefix(home).ok()) {
            if !rest.as_os_str().is_empty() {
                let above = if cfg!(target_os = "android") {
                    ""
                } else {
                    "~/"
                };
                return format!("{above}{}", rest.display());
            }
        }
    }
    root.display().to_string()
}

pub(crate) struct Parts<'a> {
    pub record: &'a Record,
    pub live: &'a Live,
    pub heard: Option<&'a FolderInfo>,
    pub unsupported: bool,
    pub watch_failed: bool,
    pub app_settings: bool,
    pub outdated: Vec<&'static str>,
}

pub(crate) fn folder_view(parts: Parts<'_>, server_url: &str, home: Option<&Path>) -> FolderView {
    let Parts {
        record,
        live,
        heard,
        unsupported,
        watch_failed,
        app_settings,
        outdated,
    } = parts;
    let state = state_of(record, live, unsupported, server_url);
    let confirm = match &live.status {
        Some(Status::NeedsConfirm(change)) if !record.paused => Some(Confirm::from(change)),
        _ => None,
    };
    FolderView {
        id: record.id.clone(),
        name: if app_settings {
            APP_SETTINGS_NAME.to_owned()
        } else {
            record
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned()
        },
        path: record.path.clone(),
        root: shown_root(&record.root, home),
        state,
        paused: record.paused,
        removing: record.removing,
        conflicts: live.conflicts,
        problems: live.problems.len(),
        transferred: live.transferred,
        confirm,
        policy: heard.map(|f| f.settings.conflict),
        last_synced_ms: record.last_synced_ms,
        // A folder which is stopped or paused says that instead
        watch_failed: watch_failed && matches!(state, State::UpToDate | State::Syncing),
        app_settings,
        outdated,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProblemView {
    pub path: String,
    pub kind: &'static str,
}

impl From<&Problem> for ProblemView {
    fn from(problem: &Problem) -> Self {
        Self {
            path: problem.path.clone(),
            kind: match problem.kind {
                ProblemKind::InvalidName => "invalid_name",
                ProblemKind::NameClash => "name_clash",
                ProblemKind::Link => "link",
                ProblemKind::Special => "special",
                ProblemKind::OtherFileSystem => "other_file_system",
                ProblemKind::Unreadable => "unreadable",
                ProblemKind::Blocked => "blocked",
                ProblemKind::BadServerEntry => "bad_server_entry",
                ProblemKind::Rejected(_) => "rejected",
                ProblemKind::Server(Failure::NoSpace) => "server_no_space",
                ProblemKind::Server(Failure::Permission) => "server_permission",
                ProblemKind::Server(Failure::Other) => "server_failed",
                ProblemKind::Failed(_) => "failed",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinohub_sync_core::protocol::MassCounts;

    fn record() -> Record {
        Record {
            id: "f".into(),
            path: "a/notes".into(),
            root: "/home/u/notes".into(),
            server: "http://s".into(),
            paused: false,
            removing: false,
            reverting: false,
            added_ms: 0,
            last_synced_ms: None,
            ignore: Vec::new(),
        }
    }

    fn live(status: Status) -> Live {
        Live {
            status: Some(status),
            ..Live::default()
        }
    }

    #[test]
    fn the_state_follows_the_report_and_the_folder() {
        let state = |record: &Record, live: &Live, unsupported, url: &str| {
            state_of(record, live, unsupported, url)
        };
        let r = record();
        assert_eq!(
            state(&r, &Live::default(), false, "http://s"),
            State::Syncing
        );
        assert_eq!(state(&r, &Live::default(), false, ""), State::NoServer);
        assert_eq!(
            state(&r, &live(Status::UpToDate), false, "http://s"),
            State::UpToDate
        );
        let gone = live(Status::RemoteFolderMissing);
        assert_eq!(state(&r, &gone, false, "http://s"), State::RemoteMissing);
        assert_eq!(
            state(&r, &gone, false, "http://other"),
            State::ServerChanged
        );
        let failed = live(Status::Failed("x".into()));
        assert_eq!(state(&r, &failed, true, "http://s"), State::Unsupported);
        assert_eq!(state(&r, &failed, false, "http://s"), State::Failed);
        let paused = Record {
            paused: true,
            ..record()
        };
        assert_eq!(state(&paused, &failed, true, "http://s"), State::Paused);
        // Switched off while a cycle runs
        let pausing = Live {
            pausing: true,
            ..live(Status::UpToDate)
        };
        assert_eq!(state(&paused, &pausing, false, "http://s"), State::Pausing);
        let removing = Record {
            removing: true,
            ..record()
        };
        assert_eq!(
            state(&removing, &pausing, false, "http://s"),
            State::Pausing
        );
        assert_eq!(
            state(&removing, &Live::default(), false, "http://s"),
            State::Removing
        );
        // An 「元に戻す」 which is not complete is said, unless the folder is stopped or asks
        let reverting = Record {
            reverting: true,
            ..record()
        };
        for status in [Status::Syncing, Status::Offline("x".into())] {
            assert_eq!(
                state(&reverting, &live(status), false, "http://s"),
                State::Reverting
            );
        }
        assert_eq!(
            state(&reverting, &live(Status::DiskFull), false, "http://s"),
            State::DiskFull
        );
    }

    #[test]
    fn conflicts_and_waiting_changes_are_counted_for_the_user() {
        let change = MassChange {
            direction: Direction::Incoming,
            counts: MassCounts {
                deleted: 240,
                changed: 0,
                total: 300,
                added: 0,
            },
            token: "t".into(),
            rolled_back: false,
        };
        let mut waiting = live(Status::NeedsConfirm(change));
        waiting.conflicts = 1;
        let view = folder_view(
            Parts {
                record: &record(),
                live: &waiting,
                heard: None,
                unsupported: false,
                watch_failed: true,
                app_settings: false,
                outdated: Vec::new(),
            },
            "http://s",
            Some(Path::new("/home/u")),
        );
        assert_eq!(view.attention(), 2);
        // Only a folder which is otherwise well says that its changes are not watched
        assert!(!view.watch_failed);
        assert_eq!(view.confirm.as_ref().map(|c| c.source), Some("server"));
        assert_eq!(view.name, "notes");
        if !cfg!(windows) {
            assert_eq!(view.root, "~/notes");
        }
        let offline = folder_view(
            Parts {
                record: &record(),
                live: &live(Status::Offline("x".into())),
                heard: None,
                unsupported: false,
                watch_failed: true,
                app_settings: false,
                outdated: Vec::new(),
            },
            "http://s",
            None,
        );
        assert_eq!(offline.attention(), 0);
        // Android: a missing permission is marked on the settings, not counted here too
        let held = |hold| {
            folder_view(
                Parts {
                    record: &record(),
                    live: &live(Status::Held(hold)),
                    heard: None,
                    unsupported: false,
                    watch_failed: false,
                    app_settings: false,
                    outdated: Vec::new(),
                },
                "http://s",
                None,
            )
        };
        let no_access = held(Hold::NoAccess);
        assert_eq!(
            (no_access.state, no_access.attention()),
            (State::NoAccess, 0)
        );
        let waiting = held(Hold::Waiting);
        assert_eq!((waiting.state, waiting.attention()), (State::Waiting, 0));
    }
}
