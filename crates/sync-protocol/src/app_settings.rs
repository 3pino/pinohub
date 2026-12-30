//! 「アプリの設定」: the settings of the apps in their common folder (`~/.3pino-works`), kept the same on a
//! user's devices. What it synchronises is fixed here: everything else (the passwords and keys, this
//! device's values, caches, logs) is never sent and never taken, by the devices and by the server.
//!
//! Of Kakiume, besides its settings, it takes the user's tables and words, its dictionaries, and its learning, which
//! is not synchronised as files are but joined line by line ([`JOURNALS`]).
//!
//! What the apps share is in `shared/`, listed as an app of its own: the themes and which theme each app uses.

/// The folder of `public/` it is, in the user's own storage on the server.
pub const PATH: &str = "apps";

/// The apps of the list, and `shared`.
pub const APPS: [&str; 6] = [
    "fixplor", "offsave", "disnans", "widfull", "kakiume", "shared",
];
/// Those a server takes which does not say which ([`crate::FolderInfo::apps`]).
pub const FIRST_APPS: [&str; 3] = ["fixplor", "offsave", "disnans"];
/// Those whose settings are in a phone's shared storage, and `shared` (the themes, which pinohub gives the apps).
/// Nothing else of the list is synchronised on a phone, and Kakiume's is not to be.
pub const PHONE_APPS: [&str; 3] = ["fixplor", "widfull", "shared"];

/// The settings files, each of one app, and the choice of themes.
const SETTINGS: [&str; 6] = [
    "fixplor/settings.jsonc",
    "offsave/settings.jsonc",
    "disnans/settings.jsonc",
    "widfull/settings.jsonc",
    "kakiume/settings.jsonc",
    "shared/settings.jsonc",
];
/// The themes: each is one CSS file here.
const THEMES: &str = "shared/themes";
/// The texts which are written and not sent, one file each.
const DRAFTS: &str = "disnans/drafts";
/// Kakiume's tables and words which are the user's, and its dictionaries: whole folders.
const KAKIUME_TREES: [&str; 2] = ["kakiume/user", KAKIUME_DICTIONARIES];
const KAKIUME_DICTIONARIES: &str = "kakiume/app/dictionaries";
/// The folders which hold the above.
const FOLDERS: [&str; 11] = [
    "fixplor",
    "offsave",
    "disnans",
    "widfull",
    DRAFTS,
    "kakiume",
    "kakiume/app",
    "kakiume/user",
    KAKIUME_DICTIONARIES,
    "shared",
    THEMES,
];

/// Kakiume's learning: lines which are only appended, each with an id of its own. They are not files of the sync, with
/// versions and conflicts: a device sends the lines it added, and takes the ones it lacks ([`crate::lines`]).
pub const JOURNALS: [&str; 2] = ["kakiume/app/learning.tsv", "kakiume/app/mode_learning.tsv"];

/// Whether a path is the settings file of an app.
pub fn is_settings(path: &str) -> bool {
    SETTINGS.contains(&path)
}

/// Whether changes of both sides are merged line by line ([`crate::lines::three_way`]): a list of words, of which one
/// which was removed must not come back with another's change. Without what both started from, as where a device joins,
/// it has the words of both.
pub fn is_merged(path: &str) -> bool {
    path == "kakiume/user/user_dictionary.tsv"
}

/// The first line of Kakiume's list of words.
const WORDS_HEADER: &[u8] = b"# kakiume-user-dictionary 1";

/// Whether a content is such a list: an empty, broken or half written one is not sent and not taken, as it would take
/// every word from the other devices.
pub fn is_word_list(bytes: &[u8]) -> bool {
    let text = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(bytes);
    let first = text.split(|&byte| byte == b'\n').next().unwrap_or_default();
    first.strip_suffix(b"\r").unwrap_or(first) == WORDS_HEADER
}

/// Whether a file of which a device has no record, and which the server has otherwise, takes the server's: what is
/// here is often what the app has just made, or a copy of an older one.
pub fn keeps_theirs(path: &str) -> bool {
    is_settings(path) || is_theme(path) || path.starts_with("kakiume/")
}

/// Whether it is large and of its own, so that one is transferred at a time and the other files go on meanwhile.
pub fn is_bulk(path: &str) -> bool {
    under(path, KAKIUME_DICTIONARIES).is_some()
}

/// The rest of a path below a folder.
fn under<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    path.strip_prefix(folder)?.strip_prefix('/')
}

/// Whether a deletion of it is never sent: a device which lacks it gets the server's again. So the
/// reset of an app on one device does not take the settings of the others with it.
pub fn stays(path: &str) -> bool {
    is_settings(path) || FOLDERS.contains(&path)
}

/// Whether a relative path is synchronised. `dir`: it is a folder.
pub fn allowed(path: &str, dir: bool) -> bool {
    // the deletion of a folder does not say that it was one, so these are allowed either way
    FOLDERS.contains(&path)
        || (!dir && (is_settings(path) || is_draft(path) || is_theme(path)))
        || KAKIUME_TREES
            .iter()
            .any(|tree| under(path, tree).is_some_and(|rest| !rest.split('/').any(is_on_the_way)))
}

/// Whether a name is of a file which a tool, an editor or the system makes on the way, or keeps for itself.
fn is_on_the_way(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let temporary = |part: &str| {
        part == "part"
            || part == "swp"
            || part
                .strip_prefix("tmp")
                .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
    };
    name.starts_with('.')
        || name.ends_with('~')
        || lower == "thumbs.db"
        || lower == "desktop.ini"
        // also with the process's number behind: `words.tsv.123.tmp`, `words.tmp123`
        || lower.split('.').skip(1).any(temporary)
}

fn is_theme(path: &str) -> bool {
    under(path, THEMES).is_some_and(|name| {
        !name.contains('/') && name.ends_with(".css") && !is_on_the_way(name)
    })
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
    fn a_list_of_words_begins_with_its_line() {
        for text in [
            "# kakiume-user-dictionary 1\n",
            "# kakiume-user-dictionary 1",
            "\u{feff}# kakiume-user-dictionary 1\r\nx\n",
        ] {
            assert!(is_word_list(text.as_bytes()), "{text:?}");
        }
        for text in [
            "",
            "\0\0\0\0",
            "x\ty\t名詞\n",
            "\n# kakiume-user-dictionary 1\n",
            "# kakiume-user-dic",
            "# kakiume-user-dictionary 12\n",
        ] {
            assert!(!is_word_list(text.as_bytes()), "{text:?}");
        }
    }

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
            "kakiume/diag/keys.log",
            "kakiume/app/old/diag/keys.log",
            "kakiume/app/models/zenz.gguf",
            "kakiume/app/local/migration-state.json",
            "kakiume/app/local/pinohub-sync.json",
            "kakiume/app/logs/ime.log",
            "kakiume/app/learning.tsv",
            "kakiume/app/mode_learning.tsv",
            "kakiume/app/move.lock",
            "kakiume/learning.tsv",
            "kakiume/romaji.tsv",
            "kakiume/mozc.kdict",
            "kakiume/dictionaries/ut.kdict",
            "kakiume/user/.git/config",
            "kakiume/user/romaji.tsv.tmp",
            "kakiume/user/user_dictionary.tsv.123.tmp",
            "kakiume/user/words.tmp123",
            "kakiume/user/romaji.tsv~",
            "kakiume/app/dictionaries/.mozc.kdict.tmp.99",
            "kakiume/app/dictionaries/ut.kdict.part",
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
            "kakiume/app/local",
            "kakiume/app/models",
            "kakiume/app/old",
            "kakiume/dictionaries",
            "kakiume/user/.git",
        ] {
            assert!(excludes.is_excluded(path, true), "{path}");
        }
        // a folder at the place of a file is not one
        assert!(excludes.is_excluded("fixplor/settings.jsonc", true));
    }

    #[test]
    fn of_kakiume_the_settings_the_users_files_and_the_dictionaries_are_files_of_the_sync() {
        let excludes = Excludes::app_settings::<&str>(&[]);
        for path in [
            "kakiume/settings.jsonc",
            "kakiume/user/romaji.tsv",
            "kakiume/user/keyevent.lua",
            "kakiume/user/user_dictionary.tsv",
            "kakiume/user/special-characters/greek.tsv",
            "kakiume/user/custom-dictionaries/own.kdict",
            "kakiume/user/my.tmpl.tsv",
            "kakiume/app/dictionaries/mozc.kdict",
        ] {
            assert!(!excludes.is_excluded(path, false), "{path}");
            assert!(keeps_theirs(path), "{path}");
        }
        for path in JOURNALS {
            assert!(excludes.is_excluded(path, false), "{path}");
        }
        assert!(is_bulk("kakiume/app/dictionaries/mozc.kdict"));
        assert!(!is_bulk("kakiume/app/dictionaries"));
        assert!(!is_bulk("kakiume/user/custom-dictionaries/own.kdict"));
        assert!(stays("kakiume/user"));
        assert!(!stays("kakiume/user/romaji.tsv"));
    }

    #[test]
    fn of_the_themes_the_css_files_and_the_choice_are_taken() {
        let excludes = Excludes::app_settings::<&str>(&[]);
        for path in [
            "shared/settings.jsonc",
            "shared/themes/さくら.css",
            "shared/themes/新しいテーマ 2.css",
        ] {
            assert!(!excludes.is_excluded(path, false), "{path}");
            assert!(keeps_theirs(path), "{path}");
        }
        for path in [
            "shared/settings.lock",
            "shared/other.jsonc",
            "shared/themes/a.txt",
            "shared/themes/.a.css",
            "shared/themes/.tmp-3pino-x.tmp",
            "shared/themes/a.css~",
            "shared/themes/old/a.css",
        ] {
            assert!(excludes.is_excluded(path, false), "{path}");
        }
        // deleting a theme reaches the other devices, deleting the choice does not
        assert!(!stays("shared/themes/さくら.css"));
        assert!(stays("shared/settings.jsonc"));
        assert!(Excludes::app_settings(&["shared"]).is_excluded("shared/settings.jsonc", false));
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
