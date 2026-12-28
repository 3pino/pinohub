//! 「アプリの設定」 on a device ([`pinohub_sync_protocol::app_settings`]): which apps are synchronised here, and
//! which of their settings files say something.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;

use app_paths::migrate::{self, ActiveSide};
use app_paths::AppPaths;
use pinohub_sync_protocol::app_settings::{is_settings, APPS, FIRST_APPS, JOURNALS, PHONE_APPS};
use pinohub_sync_protocol::exclude::Excludes;
use pinohub_sync_protocol::hash;

use crate::fsutil::join_rel;
use crate::scan::{Found, ProblemKind, Scan};

/// Which apps are ready to be synchronised on this device. The default is a PC's: those which have recorded in the
/// common folder the migration they need.
#[derive(Clone, Default)]
pub struct Apps(Option<Arc<dyn Fn() -> Vec<String> + Send + Sync>>);

impl Apps {
    /// A phone's: the apps keep their records in their own storage there, so the host says which are ready, asked
    /// at each cycle. Only those of [`PHONE_APPS`] count.
    pub fn phone(ready: impl Fn() -> Vec<String> + Send + Sync + 'static) -> Self {
        Apps(Some(Arc::new(ready)))
    }

    fn here(&self, root: &Path) -> Vec<&'static str> {
        match &self.0 {
            Some(ready) => {
                let ready = ready();
                PHONE_APPS
                    .into_iter()
                    .filter(|app| ready.iter().any(|r| r == app))
                    .collect()
            }
            None => {
                let not_ready = not_ready(root);
                APPS.into_iter()
                    .filter(|app| !not_ready.contains(app))
                    .collect()
            }
        }
    }
}

impl fmt::Debug for Apps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Apps")
    }
}

/// What of 「アプリの設定」 is synchronised on this device: the listed files of the apps which are ready here and
/// whose files the server takes (`server`: [`pinohub_sync_protocol::FolderInfo::apps`]).
pub(crate) fn excludes(apps: &Apps, root: &Path, server: &[String]) -> Excludes {
    let synchronised = synchronised(apps, root, server);
    let skip: Vec<&str> = APPS
        .into_iter()
        .filter(|app| !synchronised.contains(app))
        .collect();
    Excludes::app_settings(&skip)
}

fn synchronised(apps: &Apps, root: &Path, server: &[String]) -> Vec<&'static str> {
    let taken = |app: &str| {
        if server.is_empty() {
            FIRST_APPS.contains(&app)
        } else {
            server.iter().any(|s| s == app)
        }
    };
    let mut here = apps.here(root);
    here.retain(|app| taken(app));
    here
}

/// The journals which are synchronised on this device: Kakiume's, when it is.
pub(crate) fn journals(apps: &Apps, root: &Path, server: &[String]) -> &'static [&'static str] {
    if synchronised(apps, root, server).contains(&"kakiume") {
        &JOURNALS
    } else {
        &[]
    }
}

/// Where Kakiume's dotfiles look: while it is there, they neither write nor take Kakiume's files. It stays when the
/// synchronisation is stopped, so that an older copy of theirs does not come back.
const HAND_OVER: &str = "kakiume/app/local/pinohub-sync.json";

/// Records that Kakiume is synchronised here, before anything of it is.
pub(crate) fn hand_over(apps: &Apps, root: &Path, server: &[String]) -> io::Result<()> {
    let file = root.join(HAND_OVER);
    if !synchronised(apps, root, server).contains(&"kakiume") || file.try_exists()? {
        return Ok(());
    }
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, "{\"schemaVersion\":1}\n")
}

/// An app, and the record of a migration it has to have made. An app of an older version moves its old settings over
/// what has arrived when it is updated, so its files are left alone until then.
/// Kakiume records that a version which reads what arrives without a restart has run.
const REQUIRED: [(&str, &str); 3] = [
    ("fixplor", "index-ignore"),
    ("disnans", "settings"),
    ("kakiume", "sync"),
];

/// The apps which are not synchronised on a PC. `root`: the apps' common folder.
fn not_ready(root: &Path) -> Vec<&'static str> {
    REQUIRED
        .iter()
        .filter(|(app, id)| !migrated(root, app, id))
        .map(|(app, _)| *app)
        .collect()
}

fn migrated(root: &Path, app: &str, id: &str) -> bool {
    AppPaths::from_root(root.join(app))
        .is_ok_and(|app| matches!(migrate::active_side(&app, id), Ok(ActiveSide::New)))
}

/// The apps which have settings here and are not synchronised because their version is an older one.
pub fn outdated_apps(root: &Path) -> Vec<&'static str> {
    let mut apps = not_ready(root);
    apps.retain(|app| root.join(app).join("settings.jsonc").is_file());
    apps
}

/// What a settings file says.
#[derive(Debug, PartialEq, Eq)]
enum Says {
    Settings,
    /// Empty, or without one setting.
    Nothing,
    /// Not JSONC, or not an object: being written by hand, or cut off.
    Unreadable,
}

fn says(bytes: &[u8]) -> Says {
    let text = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(bytes);
    if text.iter().all(u8::is_ascii_whitespace) {
        return Says::Nothing;
    }
    match app_paths::jsonc::parse_value(bytes) {
        Ok(serde_json::Value::Object(entries)) => {
            let says_something = entries
                .iter()
                .any(|(key, value)| key != "schemaVersion" && key != "version" && !value.is_null());
            if says_something {
                Says::Settings
            } else {
                Says::Nothing
            }
        }
        _ => Says::Unreadable,
    }
}

/// Keeps the settings files which say nothing from being sent: one which cannot be read is left as it is, and one
/// without a setting gives way to the server's.
pub(crate) fn check_files(root: &Path, scan: &mut Scan) {
    scan.app_settings = true;
    let files: Vec<(String, String)> = scan
        .files
        .iter()
        .filter_map(|(path, found)| match found {
            Found::File { hash, .. } if is_settings(path) => Some((path.clone(), hash.clone())),
            _ => None,
        })
        .collect();
    for (path, read_as) in files {
        match fs::read(join_rel(root, &path)) {
            Ok(bytes) if hash::hash_bytes(&bytes) == read_as => match says(&bytes) {
                Says::Settings => {}
                Says::Nothing => {
                    scan.blank.insert(path);
                }
                Says::Unreadable => {
                    scan.files.remove(&path);
                    scan.problem(&path, ProblemKind::Unreadable);
                }
            },
            // it changed since it was read
            _ => {
                scan.files.remove(&path);
                scan.cache.remove(&path);
                scan.wait(&path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_settings_file_says() {
        for text in [
            r#"{"version":1,"places":[]}"#,
            "// mine\n{\"server_url\":\"http://s\",}\n",
            "\u{feff}{\"showHidden\":false}",
        ] {
            assert_eq!(says(text.as_bytes()), Says::Settings, "{text}");
        }
        for text in [
            "",
            " \n\t",
            "\u{feff}",
            "{}",
            r#"{"version":1}"#,
            "{ \"schemaVersion\": 1, \"server_url\": null } // cleared",
        ] {
            assert_eq!(says(text.as_bytes()), Says::Nothing, "{text}");
        }
        for text in ["{\"version\":1,", "[]", "null", "\0\0\0\0", "// only"] {
            assert_eq!(says(text.as_bytes()), Says::Unreadable, "{text}");
        }
    }

    #[test]
    fn an_app_is_synchronised_once_it_has_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(not_ready(root), ["fixplor", "disnans", "kakiume"]);
        assert!(outdated_apps(root).is_empty());
        for (app, ids) in [
            ("fixplor", "\"settings\""),
            ("disnans", "\"settings\""),
            ("kakiume", "\"sync\""),
        ] {
            fs::create_dir_all(root.join(app).join("local")).unwrap();
            fs::write(
                root.join(app).join("local/migration-state.json"),
                format!("{{\"schemaVersion\":1,\"migratedIds\":[{ids}]}}"),
            )
            .unwrap();
            fs::write(root.join(app).join("settings.jsonc"), "{}").unwrap();
        }
        // a Fixplor which has not moved its index's list yet
        assert_eq!(not_ready(root), ["fixplor"]);
        assert_eq!(outdated_apps(root), ["fixplor"]);
        fs::write(
            root.join("fixplor/local/migration-state.json"),
            "{\"schemaVersion\":1,\"migratedIds\":[\"settings\",\"index-ignore\"]}",
        )
        .unwrap();
        assert!(not_ready(root).is_empty());
        // the record is read where the app keeps it: `app/local/` once that is there
        fs::create_dir(root.join("fixplor/app")).unwrap();
        fs::rename(root.join("fixplor/local"), root.join("fixplor/app/local")).unwrap();
        assert!(not_ready(root).is_empty());
        // one which cannot be read says nothing about what was done
        fs::write(root.join("disnans/local/migration-state.json"), "{").unwrap();
        assert_eq!(not_ready(root), ["disnans"]);
    }
}
