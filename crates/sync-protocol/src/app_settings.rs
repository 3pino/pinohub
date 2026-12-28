//! 「アプリの設定」: the settings of the apps in their common folder (`~/.3pino-works`), kept the same on a
//! user's devices. What it synchronises is fixed here: everything else (the passwords and keys, this
//! device's values, caches, logs) is never sent and never taken, by the devices and by the server.

/// The folder of `public/` it is, in the user's own storage on the server.
pub const PATH: &str = "apps";

/// The apps of the list.
pub const APPS: [&str; 4] = ["fixplor", "offsave", "disnans", "widfull"];
/// Those a server takes which does not say which ([`crate::FolderInfo::apps`]).
pub const FIRST_APPS: [&str; 3] = ["fixplor", "offsave", "disnans"];
/// Those whose settings are in a phone's shared storage. Nothing else of the list is synchronised on a phone, and
/// Kakiume's is not to be.
pub const PHONE_APPS: [&str; 2] = ["fixplor", "widfull"];

/// The settings files, each of one app.
const SETTINGS: [&str; 4] = [
    "fixplor/settings.jsonc",
    "offsave/settings.jsonc",
    "disnans/settings.jsonc",
    "widfull/settings.jsonc",
];
/// The texts which are written and not sent, one file each.
const DRAFTS: &str = "disnans/drafts";
/// The folders which hold the above.
const FOLDERS: [&str; 5] = ["fixplor", "offsave", "disnans", "widfull", DRAFTS];

/// Whether a path is the settings file of an app.
pub fn is_settings(path: &str) -> bool {
    SETTINGS.contains(&path)
}

/// Whether a deletion of it is never sent: a device which lacks it gets the server's again. So the
/// reset of an app on one device does not take the settings of the others with it.
pub fn stays(path: &str) -> bool {
    is_settings(path) || FOLDERS.contains(&path)
}

/// Whether a relative path is synchronised. `dir`: it is a folder.
pub fn allowed(path: &str, dir: bool) -> bool {
    // the deletion of a folder does not say that it was one, so these are allowed either way
    FOLDERS.contains(&path) || (!dir && (is_settings(path) || is_draft(path)))
}

/// A draft of Disnans is named by a SHA-256.
fn is_draft(path: &str) -> bool {
    path.strip_prefix(DRAFTS)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|name| name.strip_suffix(".json"))
        .is_some_and(crate::hash::is_hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exclude::Excludes;

    const DRAFT: &str =
        "disnans/drafts/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json";

    #[test]
    fn only_the_listed_files_are_synchronised() {
        let excludes = Excludes::app_settings::<&str>(&[]);
        for path in SETTINGS.iter().copied().chain([DRAFT]) {
            assert!(!excludes.is_excluded(path, false), "{path}");
        }
        for path in FOLDERS {
            assert!(!excludes.is_excluded(path, true), "{path}");
        }
        for path in [
            "fixplor/secrets/dav-creds.json",
            "fixplor/local/device.json",
            "fixplor/cache/dir-index.txt",
            "fixplor/logs/app.log",
            "fixplor/app/secrets/dav-creds.json",
            "fixplor/app/local/migration-state.json",
            "offsave/app/secrets/session.json",
            "disnans/app/local/device.json",
            "fixplor/app/settings.jsonc",
            "fixplor/settings.jsonc.before-migration-1",
            "fixplor/settings.broken.jsonc",
            "fixplor/settings (MINI-S 12-26 14.30).jsonc",
            "fixplor/.tmp-3pino-1",
            "Fixplor/settings.jsonc",
            "pinohub/settings.jsonc",
            "pinohub/secrets/tailscale.json",
            "kakiume/settings.jsonc",
            "kakiume/diag/keys.log",
            "widfull/local/device.json",
            "offsave/secrets/token",
            "disnans/local/device.json",
            "disnans/drafts/notes.txt",
            "disnans/drafts/0123.json",
            "disnans/drafts/sub/x",
            "settings.jsonc",
            "notes.md",
            ".pino-sync/folder.json",
        ] {
            assert!(excludes.is_excluded(path, false), "{path}");
        }
        for path in [
            "fixplor/secrets",
            "disnans/drafts/sub",
            "pinohub",
            "kakiume",
        ] {
            assert!(excludes.is_excluded(path, true), "{path}");
        }
        // a folder at the place of a file is not one
        assert!(excludes.is_excluded("fixplor/settings.jsonc", true));
    }

    #[test]
    fn every_file_of_the_list_is_of_an_app_which_can_be_skipped() {
        for path in SETTINGS.iter().chain(FOLDERS.iter()) {
            let app = path.split('/').next().unwrap_or_default();
            assert!(APPS.contains(&app), "{path}");
        }
        for app in FIRST_APPS.iter().chain(PHONE_APPS.iter()) {
            assert!(APPS.contains(app), "{app}");
        }
        assert!(!PHONE_APPS.contains(&"kakiume"));
    }

    #[test]
    fn an_app_which_is_skipped_is_left_out_whole() {
        let excludes = Excludes::app_settings(&["fixplor"]);
        assert!(excludes.is_excluded("fixplor", true));
        assert!(excludes.is_excluded("fixplor/settings.jsonc", false));
        assert!(!excludes.is_excluded("offsave/settings.jsonc", false));
        assert!(!excludes.is_excluded(DRAFT, false));
    }
}
