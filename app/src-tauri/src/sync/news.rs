//! What the user is told by a notification, once: the window is often closed (Pinohub stays in the tray).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::view::{State, SyncView};

fn stopped_text(state: State) -> &'static str {
    match state {
        State::LocalMissing | State::RemoteMissing => "フォルダが見つかりません",
        State::ServerChanged => "サーバーが変更されました",
        State::DiskFull => "空き容量が不足しています",
        State::UpdateRequired => "更新が必要です",
        State::Unsupported => "サーバーが未対応です",
        _ => "同期に失敗しました",
    }
}

/// What was told. Android keeps it: the core's process starts again far more often than a PC's Pinohub.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Told {
    /// (folder, what) which was told and still holds.
    keys: HashSet<(String, String)>,
    conflicts: HashMap<String, u64>,
}

impl Told {
    /// The bodies of the notifications for what is new in `view`.
    pub fn news(&mut self, view: &SyncView) -> Vec<String> {
        let mut news = Vec::new();
        for folder in &view.folders {
            let known = self.conflicts.get(&folder.id).copied().unwrap_or(0);
            if folder.conflicts > known {
                news.push(format!("{}: 競合 {} 件", folder.name, folder.conflicts));
            }
            // none is also what is known before the first cycle: not a count to go by
            if folder.conflicts > 0 || folder.state == State::UpToDate {
                self.conflicts.insert(folder.id.clone(), folder.conflicts);
            }
            // A state which was told is told again only after the folder was well meanwhile: a folder which is
            // tried again passes through other states
            if matches!(
                folder.state,
                State::UpToDate | State::Pausing | State::Paused | State::Removing
            ) {
                self.keys.retain(|(id, _)| id != &folder.id);
            }
            let mut tell = |what: String, body: &str| {
                if self.keys.insert((folder.id.clone(), what)) {
                    news.push(format!("{}: {body}", folder.name));
                }
            };
            if let Some(confirm) = &folder.confirm {
                tell(
                    format!("confirm:{}", confirm.token),
                    "確認が必要な変更があります",
                );
            }
            // a missing permission has its own notification (Android)
            if folder.state.stopped() && folder.state != State::NoAccess {
                tell(format!("{:?}", folder.state), stopped_text(folder.state));
            }
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::super::view::FolderView;
    use super::*;

    fn folder(state: State, conflicts: u64) -> SyncView {
        SyncView {
            attention: 0,
            unreadable: false,
            folders: vec![FolderView {
                id: "f".into(),
                name: "notes".into(),
                path: "notes".into(),
                root: "~/notes".into(),
                state,
                paused: state == State::Paused,
                removing: false,
                conflicts,
                problems: 0,
                transferred: 0,
                confirm: None,
                policy: None,
                last_synced_ms: None,
                watch_failed: false,
                app_settings: false,
                outdated: Vec::new(),
            }],
        }
    }

    #[test]
    fn a_thing_is_told_once_until_the_folder_was_well() {
        let mut told = Told::default();
        assert!(told.news(&folder(State::UpToDate, 0)).is_empty());
        assert_eq!(told.news(&folder(State::UpToDate, 1)), ["notes: 競合 1 件"]);
        assert!(told.news(&folder(State::UpToDate, 1)).is_empty());
        assert_eq!(told.news(&folder(State::UpToDate, 2)), ["notes: 競合 2 件"]);
        assert!(told.news(&folder(State::UpToDate, 1)).is_empty());
        // before the first cycle after a start, nothing is known of the conflicts
        assert!(told.news(&folder(State::Syncing, 0)).is_empty());
        assert!(told.news(&folder(State::UpToDate, 1)).is_empty());

        assert_eq!(
            told.news(&folder(State::LocalMissing, 1)),
            ["notes: フォルダが見つかりません"]
        );
        assert!(told.news(&folder(State::Syncing, 1)).is_empty());
        assert!(told.news(&folder(State::LocalMissing, 1)).is_empty());
        assert!(told.news(&folder(State::UpToDate, 1)).is_empty());
        assert_eq!(told.news(&folder(State::LocalMissing, 1)).len(), 1);
        // Offline is not news: it passes
        assert!(told.news(&folder(State::Offline, 1)).is_empty());
        assert!(told.news(&folder(State::NoAccess, 1)).is_empty());
    }
}
