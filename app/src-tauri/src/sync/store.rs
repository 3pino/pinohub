//! 「アプリの設定」 is in its own file (`app-settings.json`): a version of before it neither reads it nor writes it away.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri_kit::app_paths;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Record {
    /// The server's id.
    pub id: String,
    /// Relative to `public/`.
    pub path: String,
    pub root: PathBuf,
    /// The server's address when it was added.
    pub server: String,
    #[serde(default)]
    pub paused: bool,
    /// It was asked to be removed; finished at the next start if Pinohub ended first.
    #[serde(default)]
    pub removing: bool,
    /// An 「元に戻す」 was asked and is not complete.
    #[serde(default)]
    pub reverting: bool,
    pub added_ms: i64,
    #[serde(default)]
    pub last_synced_ms: Option<i64>,
    /// What this device leaves out besides the folder's list (gitignore syntax).
    #[serde(default)]
    pub ignore: Vec<String>,
    /// A save whose end is not known. `ignore` has the lines from before it and of it until it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsettled: Option<Unsettled>,
}

/// A save which changes the folder's list and this device's lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Unsettled {
    /// The folder's list which the save starts from, and the one which it writes.
    pub base: Vec<String>,
    pub all: Vec<String>,
    /// This device's lines before it and with it.
    pub before: Vec<String>,
    pub here: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Folders {
    folders: Vec<Record>,
}

/// An id which can name a file: it comes from the server.
pub(crate) fn usable_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) struct Store {
    pub dir: PathBuf,
}

impl Store {
    fn file(&self) -> PathBuf {
        self.dir.join("folders.json")
    }

    fn app_settings_file(&self) -> PathBuf {
        self.dir.join("app-settings.json")
    }

    /// None: not started. As [`Self::load`] for a file which cannot be read; a broken one is kept aside, and 「開始」
    /// makes it again.
    pub fn load_app_settings(&self) -> Result<Option<Record>, io::ErrorKind> {
        let bytes = match fs::read(self.app_settings_file()) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.kind()),
        };
        match serde_json::from_slice::<Record>(&bytes) {
            Ok(record) => Ok(Some(record).filter(|r| usable_id(&r.id))),
            Err(_) => {
                crate::diag::warn(
                    "sync",
                    "the record of the apps' settings is broken; it is kept aside",
                );
                fs::rename(
                    self.app_settings_file(),
                    self.dir.join("app-settings.broken.json"),
                )
                .map_err(|e| e.kind())?;
                Ok(None)
            }
        }
    }

    pub fn save_app_settings(&self, record: Option<&Record>) -> Result<(), String> {
        let written = match record {
            Some(record) => serde_json::to_vec_pretty(record)
                .map_err(io::Error::from)
                .and_then(|bytes| app_paths::fs::atomic_write(&self.app_settings_file(), &bytes)),
            None => match fs::remove_file(self.app_settings_file()) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        written.map_err(|e| {
            crate::diag::warn("sync", &format!("cannot save the folders: {}", e.kind()));
            "設定を保存できません".to_owned()
        })
    }

    /// `Err`: the file is there and cannot be read (not permitted, locked by another program); it must not be written
    /// over. A broken one is kept aside: the folders are added again by the user, and nothing is lost, since a folder
    /// keeps its marker.
    pub fn load(&self) -> Result<Vec<Record>, io::ErrorKind> {
        let bytes = match fs::read(self.file()) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.kind()),
        };
        match serde_json::from_slice::<Folders>(&bytes) {
            Ok(mut saved) => {
                saved.folders.retain(|r| usable_id(&r.id));
                Ok(saved.folders)
            }
            Err(_) => {
                crate::diag::warn("sync", "the list of folders is broken; it is kept aside");
                fs::rename(self.file(), self.dir.join("folders.broken.json"))
                    .map_err(|e| e.kind())?;
                Ok(Vec::new())
            }
        }
    }

    pub fn save(&self, records: &[Record]) -> Result<(), String> {
        let saved = Folders {
            folders: records.to_vec(),
        };
        serde_json::to_vec_pretty(&saved)
            .map_err(io::Error::from)
            .and_then(|bytes| app_paths::fs::atomic_write(&self.file(), &bytes))
            .map_err(|e| {
                crate::diag::warn("sync", &format!("cannot save the folders: {}", e.kind()));
                "設定を保存できません".to_owned()
            })
    }

    pub fn state_db(&self, id: &str) -> PathBuf {
        self.dir.join("state").join(format!("{id}.db"))
    }

    /// An old state must not be taken for what a folder which is added now had in common with the server: what it
    /// lists and the folder lacks would be sent as deleted.
    pub fn remove_state(&self, id: &str) -> Result<(), String> {
        let db = self.state_db(id);
        for suffix in ["", "-wal", "-shm"] {
            let mut name = db.clone().into_os_string();
            name.push(suffix);
            match fs::remove_file(name) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    crate::diag::warn("sync", &format!("cannot remove a state: {}", e.kind()));
                    return Err("以前の状態を削除できません".into());
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// True: `root` has the marker (`.pino-sync/folder.json`) of the sync folder `id`.
    pub fn marker_is(root: &std::path::Path, id: &str) -> bool {
        fs::read(root.join(".pino-sync").join("folder.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|marker| marker["folderId"] == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_kept_and_a_broken_list_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            dir: dir.path().join("sync"),
        };
        assert!(store.load().unwrap().is_empty());
        let record = Record {
            id: "f1".into(),
            path: "notes".into(),
            root: dir.path().join("notes"),
            server: "http://s:8100".into(),
            paused: true,
            removing: false,
            reverting: true,
            added_ms: 1,
            last_synced_ms: None,
            ignore: vec!["*.mp4".into()],
            unsettled: Some(Unsettled {
                base: vec!["*.tmp".into()],
                all: Vec::new(),
                before: Vec::new(),
                here: vec!["*.tmp".into()],
            }),
        };
        store.save(std::slice::from_ref(&record)).unwrap();
        assert_eq!(store.load().unwrap(), std::slice::from_ref(&record));

        // An id which would name a file elsewhere is not used
        let outside = Record {
            id: "../x".into(),
            ..record
        };
        store.save(&[outside]).unwrap();
        assert!(store.load().unwrap().is_empty());

        fs::write(store.file(), "{").unwrap();
        assert!(store.load().unwrap().is_empty());
        assert!(store.dir.join("folders.broken.json").exists());

        // One which cannot be read is not taken for an empty list
        fs::create_dir(store.file()).unwrap();
        assert!(store.load().is_err());
    }
}
