//! What the user is told by a notification, once: the window is often closed (Pinohub stays in the tray).

use std::collections::{HashMap, HashSet};

use super::view::{LargeChange, State, SyncView};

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

/// The notification of a change which deleted or rewrote many files.
pub(crate) fn large_text(folder: &str, change: &LargeChange) -> String {
    let who = match (&change.who.device, change.who.this_device) {
        (_, true) => "このデバイスが",
        (device, false) if device.is_empty() => "共有で",
        (device, false) => return format!("{folder}: {device} が {}", what(change)),
    };
    format!("{folder}: {who} {}", what(change))
}

fn what(change: &LargeChange) -> String {
    match (change.deleted, change.changed) {
        (deleted, 0) => format!("{deleted} 件を削除"),
        (0, changed) => format!("{changed} 件を変更"),
        (deleted, changed) => format!("{deleted} 件を削除、{changed} 件を変更"),
    }
}

#[derive(Default)]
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
            let known = self.conflicts.insert(folder.id.clone(), folder.conflicts);
            if folder.conflicts > known.unwrap_or(0) {
                news.push(format!("{}: 競合 {} 件", folder.name, folder.conflicts));
            }
            // A state which was told is told again only after the folder was well meanwhile: a folder which is
            // tried again passes through other states
            if matches!(
                folder.state,
                State::UpToDate | State::Pausing | State::Paused | State::Removing
            ) {
                self.keys
                    .retain(|(id, what)| id != &folder.id || what == "stale");
            }
            if !folder.stale {
                self.keys.remove(&(folder.id.clone(), "stale".into()));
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
            if folder.state.stopped() {
                tell(format!("{:?}", folder.state), stopped_text(folder.state));
            }
            if folder.stale {
                tell("stale".into(), "1 日以上同期していません");
            }
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::super::view::{FolderView, Who};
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
                large: Vec::new(),
                policy: None,
                excludes: Vec::new(),
                last_synced_ms: None,
                stale: false,
                watch_failed: false,
            }],
        }
    }

    #[test]
    fn a_large_change_names_who_and_what() {
        let change = |device: &str, this_device, deleted, changed| LargeChange {
            id: "c".into(),
            who: Who {
                device: device.into(),
                this_device,
            },
            at_ms: 0,
            deleted,
            changed,
        };
        let text = |c: LargeChange| large_text("notes", &c);
        assert_eq!(
            text(change("MINI-S", false, 312, 0)),
            "notes: MINI-S が 312 件を削除"
        );
        assert_eq!(
            text(change("PC", true, 0, 40)),
            "notes: このデバイスが 40 件を変更"
        );
        assert_eq!(
            text(change("", false, 30, 2)),
            "notes: 共有で 30 件を削除、2 件を変更"
        );
    }

    #[test]
    fn a_thing_is_told_once_until_the_folder_was_well() {
        let mut told = Told::default();
        assert!(told.news(&folder(State::UpToDate, 0)).is_empty());
        assert_eq!(told.news(&folder(State::UpToDate, 1)), ["notes: 競合 1 件"]);
        assert!(told.news(&folder(State::UpToDate, 1)).is_empty());
        assert_eq!(told.news(&folder(State::UpToDate, 2)), ["notes: 競合 2 件"]);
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
    }
}
