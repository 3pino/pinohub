//! What is never synchronised: the default list and each sync folder's own list (gitignore
//! syntax). Excluding is not deleting: an excluded file stays wherever it is.

use std::fmt;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::path;

pub const DEFAULT_EXCLUDES: &[&str] = &[
    ".pino-sync",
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

/// The defaults (matched without case, as Windows does) and a folder's own patterns. The two are
/// separate, so that no `!` pattern of a folder brings back what is excluded by default.
#[derive(Debug, Clone)]
pub struct Excludes {
    defaults: Gitignore,
    own: Gitignore,
}

fn build<S: AsRef<str>>(lines: &[S], case_insensitive: bool) -> Result<Gitignore, ExcludeError> {
    let fail = |e: ignore::Error| ExcludeError(e.to_string());
    let mut builder = GitignoreBuilder::new("");
    builder.case_insensitive(case_insensitive).map_err(fail)?;
    for line in lines {
        builder.add_line(None, line.as_ref()).map_err(fail)?;
    }
    builder.build().map_err(fail)
}

impl Excludes {
    pub fn new<S: AsRef<str>>(own: &[S]) -> Result<Self, ExcludeError> {
        Ok(Self {
            defaults: build(DEFAULT_EXCLUDES, true)?,
            own: build(own, false)?,
        })
    }

    /// Whether a relative path is excluded, by itself or by a folder above it.
    pub fn is_excluded(&self, path: &str, is_dir: bool) -> bool {
        path::ancestors(path).any(|dir| self.matches(dir, true)) || self.matches(path, is_dir)
    }

    fn matches(&self, path: &str, is_dir: bool) -> bool {
        self.defaults.matched(path, is_dir).is_ignore()
            || self.own.matched(path, is_dir).is_ignore()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excluded(e: &Excludes, path: &str) -> bool {
        e.is_excluded(path, false)
    }

    #[test]
    fn the_defaults() {
        let e = Excludes::new::<&str>(&[]).unwrap();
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
    fn a_folders_own_patterns_cannot_bring_the_defaults_back() {
        let e = Excludes::new(&[".mcp.json", "/private/", "!*.tmp", "!.pino-sync"]).unwrap();
        assert!(excluded(&e, ".mcp.json"));
        assert!(excluded(&e, "a/.mcp.json"));
        assert!(excluded(&e, "private/a.md"));
        assert!(!excluded(&e, "a/private/a.md"));
        assert!(excluded(&e, "x.tmp"));
        assert!(excluded(&e, ".pino-sync/folder.json"));
    }
}
