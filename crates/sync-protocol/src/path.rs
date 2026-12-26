//! Names and paths inside a sync folder. A path is relative to the folder and `/`-separated, and
//! every component follows the rules of the shared folder (names which Windows cannot use are
//! refused). The server and the devices check every path they receive with [`check_path`].

use std::fmt;

use unicode_normalization::UnicodeNormalization;

/// The folder of a device's marker, temporary files and trash, at the top of a sync folder.
pub const MARKER_DIR: &str = ".pino-sync";
/// The marker of the shared storage.
const SHARE_MARKER: &str = ".pino-shared-id";
/// The server's own files on the share.
const INTERNAL_PREFIX: &str = ".disnans-";
pub const MAX_NAME_BYTES: usize = 255;
pub const MAX_PATH_BYTES: usize = 4096;

/// Names Windows reserves, with or without an extension. The superscript digits count as digits.
const RESERVED: [&str; 32] = [
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³", "CONIN$", "CONOUT$",
];

/// Characters Windows cannot use (`/` and `\` included).
const FORBIDDEN_CHARS: &str = "<>:\"/\\|?*";

/// Why a name cannot be synchronised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    Dots,
    Internal,
    Edge,
    Character,
    Reserved,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NameError::Empty => "empty name",
            NameError::TooLong => "name too long",
            NameError::Dots => "`.` or `..`",
            NameError::Internal => "name reserved for the server",
            NameError::Edge => "leading space, or trailing space or period",
            NameError::Character => "character which cannot be used",
            NameError::Reserved => "name reserved by Windows",
        })
    }
}

impl std::error::Error for NameError {}

/// Whether one component of a path can be synchronised.
pub fn check_name(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(NameError::TooLong);
    }
    if name == "." || name == ".." {
        return Err(NameError::Dots);
    }
    if name.to_ascii_lowercase().starts_with(INTERNAL_PREFIX)
        || name.eq_ignore_ascii_case(SHARE_MARKER)
    {
        return Err(NameError::Internal);
    }
    if name.ends_with('.') || name.ends_with(' ') || name.starts_with(' ') {
        return Err(NameError::Edge);
    }
    if name
        .chars()
        .any(|c| c.is_control() || FORBIDDEN_CHARS.contains(c))
    {
        return Err(NameError::Character);
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        return Err(NameError::Reserved);
    }
    Ok(())
}

/// Whether a whole relative path can be synchronised. Refuses absolute paths, `..`, drive letters
/// and backslashes, as each component must pass [`check_name`].
pub fn check_path(path: &str) -> Result<(), NameError> {
    if path.len() > MAX_PATH_BYTES {
        return Err(NameError::TooLong);
    }
    path.split('/').try_for_each(check_name)
}

/// What two names which differ only by case (or Unicode normalisation) share. Two paths with the
/// same key cannot both be synchronised.
pub fn name_key(name: &str) -> String {
    name.nfc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .nfc()
        .collect()
}

/// [`name_key`] of every component.
pub fn path_key(path: &str) -> String {
    path.split('/').map(name_key).collect::<Vec<_>>().join("/")
}

pub fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(parent, _)| parent)
}

pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn join(dir: Option<&str>, name: &str) -> String {
    match dir {
        Some(dir) => format!("{dir}/{name}"),
        None => name.to_owned(),
    }
}

/// Whether `path` is inside the folder `dir` (not `dir` itself).
pub fn is_under(path: &str, dir: &str) -> bool {
    path.len() > dir.len() && path.starts_with(dir) && path.as_bytes()[dir.len()] == b'/'
}

/// The folders above a path, the outermost first: `a`, `a/b` for `a/b/c`.
pub fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(i, _)| &path[..i])
}

pub fn depth(path: &str) -> usize {
    path.matches('/').count()
}

/// A file inside an `.obsidian` folder: Obsidian's settings.
pub fn is_obsidian_setting(path: &str) -> bool {
    parent(path).is_some_and(|dir| dir.split('/').any(|c| c.eq_ignore_ascii_case(".obsidian")))
}

/// The name of a copy kept beside `name`: `stem (label stamp).ext`, and `... 2` and so on.
/// The result is a usable name when `name` is one.
pub fn conflict_name(name: &str, label: &str, stamp: &str, n: u32) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    let label: String = label
        .chars()
        .map(|c| {
            if c.is_control() || FORBIDDEN_CHARS.contains(c) {
                '-'
            } else {
                c
            }
        })
        .take(40)
        .collect();
    let number = if n > 1 {
        format!(" {n}")
    } else {
        String::new()
    };
    let suffix = format!(" ({} {stamp}){number}", label.trim());
    let ext = if suffix.len() + ext.len() >= MAX_NAME_BYTES / 2 {
        ""
    } else {
        ext
    };
    let mut cut = stem.len().min(MAX_NAME_BYTES - suffix.len() - ext.len());
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{suffix}{ext}", &stem[..cut])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_pass() {
        for p in [
            "a.md",
            "日記/2026-12-26.md",
            ".obsidian/app.json",
            "a b/c d.tar.gz",
            "CONTACT.txt",
            "COM10",
        ] {
            assert_eq!(check_path(p), Ok(()), "{p}");
        }
    }

    #[test]
    fn unsafe_paths_are_refused() {
        for p in [
            "",
            "/etc/passwd",
            "a/../b",
            "..",
            "./a",
            "a//b",
            "a/",
            "C:",
            "C:/x",
            "a\\b",
            "..\\x",
            "a\0b",
            "a:b",
            "what?.md",
            "x /y",
            "trailing.",
            " lead",
            "con",
            "nul.txt",
            "lpt1 .log",
            ".disnans-sync/x",
            ".DISNANS-tmp-1",
            ".pino-shared-id",
        ] {
            assert!(check_path(p).is_err(), "{p:?}");
        }
        assert!(check_path(&"a".repeat(256)).is_err());
        assert!(check_path(&"a/".repeat(3000)).is_err());
    }

    #[test]
    fn names_differing_by_case_or_normalisation_share_a_key() {
        assert_eq!(path_key("Notes/A.md"), path_key("notes/a.MD"));
        assert_eq!(name_key("\u{304b}\u{3099}"), name_key("\u{304c}"));
        assert_ne!(name_key("a.md"), name_key("a .md"));
    }

    #[test]
    fn conflict_names_stay_usable() {
        assert_eq!(
            conflict_name("a.md", "MINI-S", "12-26 14.30", 1),
            "a (MINI-S 12-26 14.30).md"
        );
        assert_eq!(
            conflict_name(".env", "a/b:c", "12-26 14.30", 2),
            ".env (a-b-c 12-26 14.30) 2"
        );
        let long = format!("{}.md", "あ".repeat(84));
        let copy = conflict_name(&long, "NucBox", "12-26 14.30", 1);
        assert!(copy.len() <= MAX_NAME_BYTES);
        assert_eq!(check_name(&copy), Ok(()));
        assert!(copy.ends_with(".md"));
    }

    #[test]
    fn folders_and_ancestors() {
        assert!(is_under("a/b", "a"));
        assert!(!is_under("ab", "a"));
        assert!(!is_under("a", "a"));
        assert_eq!(ancestors("a/b/c").collect::<Vec<_>>(), ["a", "a/b"]);
        assert!(is_obsidian_setting(".obsidian/app.json"));
        assert!(is_obsidian_setting("vault/.obsidian/plugins/x/data.json"));
        assert!(!is_obsidian_setting("notes/.obsidian"));
    }
}
