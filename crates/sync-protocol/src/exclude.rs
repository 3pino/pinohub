//! What is not synchronised (gitignore syntax). Excluding is not deleting: an excluded file stays
//! wherever it is.
//!
//! A sync folder has one list for all devices ([`patterns`]), which starts as [`DEFAULT_EXCLUDES`]
//! and can be edited. The sync's own folder is excluded besides it, whatever the list says.

use std::fmt;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::{app_settings, path, FolderSettings};

/// Never synchronised, and not part of any list.
const FIXED: &[&str] = &[path::MARKER_DIR];

pub const DEFAULT_EXCLUDES: &[&str] = &[
    ".git/",
    ".stfolder",
    ".stversions/",
    ".syncthing.*.tmp",
    "~syncthing~*",
    "~$*",
    "*.tmp",
    "*.part",
    "*.swp",
    ".~lock.*#",
    ".DS_Store",
    "Thumbs.db",
    "desktop.ini",
    "**/.obsidian/workspace.json",
    "**/.obsidian/workspace-mobile.json",
];

/// A line of a folder's list which is not a usable pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludeError(pub String);

impl fmt::Display for ExcludeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid exclude pattern: {}", self.0)
    }
}

impl std::error::Error for ExcludeError {}

/// The list of a sync folder for all devices, as it is shown and edited.
pub fn patterns(settings: &FolderSettings) -> Vec<String> {
    match &settings.ignore {
        Some(list) => list.clone(),
        // a folder whose list was never edited
        None => DEFAULT_EXCLUDES
            .iter()
            .map(|line| (*line).to_owned())
            .chain(settings.excludes.iter().cloned())
            .collect(),
    }
}

/// The fixed exclusions and a list, and what one device leaves out besides. They are separate, so
/// that no `!` pattern of one brings back what another excludes. A default pattern is matched
/// without case, as Windows does.
#[derive(Debug, Clone)]
pub struct Excludes {
    fixed: Gitignore,
    list: Gitignore,
    here: Option<Gitignore>,
    /// 「アプリの設定」 ([`app_settings`]): the apps which are left out of it.
    app_settings: Option<Vec<String>>,
}

/// `plain`: whether a line is matched without case.
fn build<S: AsRef<str>>(
    lines: &[S],
    plain: impl Fn(&str) -> bool,
) -> Result<Gitignore, ExcludeError> {
    let fail = |e: ignore::Error| ExcludeError(e.to_string());
    let mut builder = GitignoreBuilder::new("");
    for line in lines {
        let line = line.as_ref();
        builder.case_insensitive(plain(line)).map_err(fail)?;
        builder.add_line(None, line).map_err(fail)?;
    }
    builder.build().map_err(fail)
}

impl Excludes {
    /// The fixed exclusions and `list`.
    pub fn new<S: AsRef<str>>(list: &[S]) -> Result<Self, ExcludeError> {
        Ok(Self {
            fixed: build(FIXED, |_| true)?,
            list: build(list, |line| DEFAULT_EXCLUDES.contains(&line))?,
            here: None,
            app_settings: None,
        })
    }

    /// 「アプリの設定」: only what [`app_settings`] lists, without the apps of `skip`. No list of the
    /// folder or of a device changes it.
    pub fn app_settings<S: AsRef<str>>(skip: &[S]) -> Self {
        Self {
            fixed: Gitignore::empty(),
            list: Gitignore::empty(),
            here: None,
            app_settings: Some(skip.iter().map(|s| s.as_ref().to_owned()).collect()),
        }
    }

    /// With what one device leaves out too.
    pub fn and_here<S: AsRef<str>>(mut self, lines: &[S]) -> Result<Self, ExcludeError> {
        let plain = |line: &str| DEFAULT_EXCLUDES.contains(&line);
        self.here = Some(build(lines, plain)?);
        Ok(self)
    }

    /// What a sync folder excludes on all devices.
    pub fn of(settings: &FolderSettings) -> Result<Self, ExcludeError> {
        Self::new(&patterns(settings))
    }

    /// Whether a relative path is excluded, by itself or by a folder above it.
    pub fn is_excluded(&self, path: &str, is_dir: bool) -> bool {
        path::ancestors(path).any(|dir| self.matches(dir, true)) || self.matches(path, is_dir)
    }

    fn matches(&self, path: &str, is_dir: bool) -> bool {
        if let Some(skip) = &self.app_settings {
            let app = path.split('/').next().unwrap_or_default();
            return !app_settings::allowed(path, is_dir) || skip.iter().any(|s| s == app);
        }
        [Some(&self.fixed), Some(&self.list), self.here.as_ref()]
            .into_iter()
            .flatten()
            .any(|list| list.matched(path, is_dir).is_ignore())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excluded(e: &Excludes, path: &str) -> bool {
        e.is_excluded(path, false)
    }

    fn settings(excludes: &[&str], ignore: Option<&[&str]>) -> FolderSettings {
        let owned = |list: &[&str]| list.iter().map(|l| (*l).to_owned()).collect();
        FolderSettings {
            excludes: owned(excludes),
            ignore: ignore.map(owned),
            ..FolderSettings::default()
        }
    }

    #[test]
    fn the_defaults() {
        let e = Excludes::of(&FolderSettings::default()).unwrap();
        for p in [
            ".pino-sync/folder.json",
            "sub/.pino-sync/x",
            ".git/config",
            "a/.git/HEAD",
            ".stfolder",
            ".stversions/a.md",
            ".syncthing.a.md.tmp",
            "~syncthing~a.md.tmp",
            "~$report.docx",
            "x.tmp",
            "X.TMP",
            "a/b.part",
            ".a.swp",
            ".~lock.a.odt#",
            ".DS_Store",
            "a/thumbs.db",
            "Desktop.ini",
            ".obsidian/workspace.json",
            "vault/.obsidian/workspace-mobile.json",
        ] {
            assert!(excluded(&e, p), "{p}");
        }
        for p in [
            "a.md",
            ".gitignore",
            ".obsidian/app.json",
            "workspace.json",
            "tmp/a.md",
            ".trash/a.md",
        ] {
            assert!(!excluded(&e, p), "{p}");
        }
        // `.git/` is for folders: a file of that name (a worktree) is an ordinary file
        assert!(!excluded(&e, ".git"));
        assert!(e.is_excluded(".git", true));
    }

    #[test]
    fn a_folders_own_patterns_add_to_the_defaults() {
        let own = settings(&[".mcp.json", "/private/", "!.pino-sync"], None);
        let e = Excludes::of(&own).unwrap();
        assert!(excluded(&e, ".mcp.json"));
        assert!(excluded(&e, "a/.mcp.json"));
        assert!(excluded(&e, "private/a.md"));
        assert!(!excluded(&e, "a/private/a.md"));
        assert!(excluded(&e, "x.tmp"));
        assert!(excluded(&e, ".pino-sync/folder.json"));
    }

    #[test]
    fn an_edited_list_takes_the_place_of_the_defaults() {
        let edited = settings(
            &["ignored"],
            Some(&["*.tmp", "!keep.tmp", "Secret/", "!.pino-sync"]),
        );
        let e = Excludes::of(&edited).unwrap();
        assert!(excluded(&e, "a.TMP"));
        assert!(!excluded(&e, "keep.tmp"));
        assert!(excluded(&e, "Secret/a.md"));
        assert!(!excluded(&e, "secret/a.md"));
        // removed from the list
        assert!(!excluded(&e, ".git/config"));
        assert!(!excluded(&e, "ignored"));
        assert!(excluded(&e, ".pino-sync/folder.json"));
        let nothing = Excludes::of(&settings(&[], Some(&[]))).unwrap();
        assert!(!excluded(&nothing, "a.tmp"));
        assert!(excluded(&nothing, ".pino-sync/folder.json"));
    }

    #[test]
    fn what_a_device_leaves_out_adds_to_the_folders_list() {
        let e = Excludes::of(&FolderSettings::default())
            .unwrap()
            .and_here(&["*.mp4", "/videos/", "!x.tmp"])
            .unwrap();
        assert!(excluded(&e, "a/b.mp4"));
        assert!(excluded(&e, "videos/a.md"));
        assert!(!excluded(&e, "a/videos/a.md"));
        // a device brings back nothing of what the folder excludes
        assert!(excluded(&e, "x.tmp"));
        assert!(!excluded(&e, "a.md"));
    }
}
