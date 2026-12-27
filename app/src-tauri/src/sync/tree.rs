//! The files of a sync folder as a tree, to choose what is not synchronised: this device's and the server's together.
//! A list is in gitignore syntax; choosing a file or a folder adds the line which is exactly it, and choosing it back
//! takes that line away or, where another line of the list matches too, adds the `!` of it.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use pinohub_sync_core::protocol::exclude::{ExcludeError, Excludes};
use pinohub_sync_core::protocol::path as names;
use serde::{Deserialize, Serialize};

/// Which of the two lists is being chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    /// The folder's, for all devices.
    All,
    /// This device's besides it.
    Here,
}

/// A file or folder of a level of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// The files in a folder.
    pub files: u64,
    /// Not synchronised, by the list of the scope or (`Here`) by that of all devices.
    pub excluded: bool,
    /// Excluded by a folder above it, or for this device by the list of all devices: not to be chosen here.
    pub locked: bool,
    /// What turns `excluded` round, in the list of the scope.
    pub toggle: Edit,
}

/// A change of a list: every line which is `drop` leaves it, then `add` is put at its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Edit {
    pub drop: String,
    pub add: Option<String>,
}

/// The rows right under a folder (`""`: the top).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Level {
    pub dir: String,
    pub rows: Vec<Row>,
}

/// The lists to show the tree with.
pub(crate) struct Lists<'a> {
    pub all: &'a [String],
    pub here: &'a [String],
}

impl Lists<'_> {
    /// The list of the scope, and its matcher.
    fn of(&self, scope: Scope) -> Result<(&[String], Excludes), ExcludeError> {
        let list = match scope {
            Scope::All => self.all,
            Scope::Here => self.here,
        };
        Ok((list, alone(list, scope)?))
    }
}

/// The matcher of one list of a scope, and nothing of the other's.
fn alone(list: &[String], scope: Scope) -> Result<Excludes, ExcludeError> {
    match scope {
        Scope::All => Excludes::new(list),
        Scope::Here => Excludes::new::<&str>(&[])?.and_here(list),
    }
}

/// The change which turns round whether `list` excludes the path (`excluded` now).
fn toggle(
    list: &[String],
    scope: Scope,
    path: &str,
    dir: bool,
    excluded: bool,
) -> Result<Edit, ExcludeError> {
    let own = line(path, dir);
    let not = format!("!{own}");
    // Leaving out: the line, unless its `!` was all that kept the path. The other way round alike
    let (drop, add) = if excluded { (own, not) } else { (not, own) };
    let still = if list.contains(&drop) {
        let rest: Vec<String> = list.iter().filter(|l| **l != drop).cloned().collect();
        alone(&rest, scope)?.is_excluded(path, dir) == excluded
    } else {
        true
    };
    Ok(Edit {
        drop,
        add: still.then_some(add),
    })
}

/// The line of a list which is exactly this path.
pub(crate) fn line(path: &str, dir: bool) -> String {
    let mut line = String::from("/");
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | '{' | '}') {
            line.push('\\');
        }
        line.push(c);
    }
    if dir {
        line.push('/');
    } else if line.ends_with(' ') {
        // a space at the end of a line is dropped unless it is escaped
        line.pop();
        line.push_str("\\ ");
    }
    line
}

/// Every file and folder of both sides, by relative path.
#[derive(Debug, Default)]
pub(crate) struct Listing {
    /// None: a folder.
    entries: BTreeMap<String, Option<u64>>,
}

impl Listing {
    /// A file or folder of either side; what was there already is kept.
    pub fn insert(&mut self, path: &str, size: Option<u64>) {
        for dir in names::ancestors(path) {
            self.entries.entry(dir.to_owned()).or_insert(None);
        }
        self.entries.entry(path.to_owned()).or_insert(size);
    }

    /// Adds what a folder of this device holds. Links and what cannot be read are left out.
    pub fn walk(&mut self, root: &Path) {
        let mut open = vec![(root.to_path_buf(), None::<String>)];
        while let Some((at, dir)) = open.pop() {
            let Ok(read) = fs::read_dir(&at) else {
                continue;
            };
            for entry in read.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name == names::MARKER_DIR {
                    continue;
                }
                let path = names::join(dir.as_deref(), &name);
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => {
                        self.insert(&path, None);
                        open.push((entry.path(), Some(path)));
                    }
                    Ok(kind) if kind.is_file() => {
                        let size = entry.metadata().map_or(0, |m| m.len());
                        self.insert(&path, Some(size));
                    }
                    _ => {}
                }
            }
        }
    }

    /// The files which `excludes` leaves out, and those it keeps: how many of each, and their bytes.
    pub fn count(&self, excludes: &Excludes) -> ((u64, u64), (u64, u64)) {
        let (mut out, mut kept) = ((0, 0), (0, 0));
        for (path, size) in &self.entries {
            if let Some(size) = size {
                let side = if excludes.is_excluded(path, false) {
                    &mut out
                } else {
                    &mut kept
                };
                side.0 += 1;
                side.1 += size;
            }
        }
        (out, kept)
    }

    /// The rows right under `dir`, the folders first.
    pub fn level(&self, dir: &str, lists: &Lists, scope: Scope) -> Result<Level, ExcludeError> {
        let (_, all) = lists.of(Scope::All)?;
        let (list, own) = lists.of(scope)?;
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut rows = Vec::new();
        let under = self
            .entries
            .range(prefix.clone()..)
            .take_while(|(path, _)| path.starts_with(&prefix));
        for (path, size) in under {
            let name = &path[prefix.len()..];
            if name.is_empty() || name.contains('/') {
                continue;
            }
            let is_dir = size.is_none();
            let (size, files) = match size {
                Some(size) => (*size, 1),
                None => self.inside(path),
            };
            let by_all = scope == Scope::Here && all.is_excluded(path, is_dir);
            let excluded = by_all || own.is_excluded(path, is_dir);
            let locked = by_all || names::ancestors(path).any(|d| own.is_excluded(d, true));
            let toggle = toggle(list, scope, path, is_dir, excluded)?;
            rows.push(Row {
                name: name.to_owned(),
                path: path.clone(),
                dir: is_dir,
                size,
                files,
                excluded,
                locked,
                toggle,
            });
        }
        rows.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
        Ok(Level {
            dir: dir.to_owned(),
            rows,
        })
    }

    /// The bytes and the number of the files in a folder.
    fn inside(&self, dir: &str) -> (u64, u64) {
        let prefix = format!("{dir}/");
        self.entries
            .range(prefix.clone()..)
            .take_while(|(path, _)| path.starts_with(&prefix))
            .filter_map(|(_, size)| *size)
            .fold((0, 0), |(bytes, files), size| (bytes + size, files + 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lists(list: &[&str]) -> Vec<String> {
        list.iter().map(|l| (*l).to_owned()).collect()
    }

    #[test]
    fn a_line_leaves_out_exactly_its_path() {
        for (path, other) in [
            ("a*b.md", "axxb.md"),
            ("q?.md", "qx.md"),
            ("[1].md", "1.md"),
            ("{a,b}.md", "a.md"),
            ("#note", "x/#note"),
            ("!bang", "bang"),
            ("end ", "end"),
            ("添付/video.mp4", "video.mp4"),
        ] {
            let list = [line(path, false)];
            let excludes = Excludes::new(&list).unwrap();
            assert!(excludes.is_excluded(path, false), "{path}: {list:?}");
            assert!(!excludes.is_excluded(other, false), "{other}: {list:?}");
        }
        let folder = [line("a/b", true)];
        let excludes = Excludes::new(&folder).unwrap();
        assert!(excludes.is_excluded("a/b/c.md", false));
        assert!(!excludes.is_excluded("x/a/b/c.md", false));
        assert!(!excludes.is_excluded("a/b", false));
    }

    #[test]
    fn a_level_says_what_is_left_out_and_what_can_be_chosen_again() {
        let mut listing = Listing::default();
        listing.insert("notes/a.md", Some(1));
        listing.insert("notes/video/b.mp4", Some(10));
        listing.insert(".obsidian/workspace.json", Some(2));
        listing.insert("c.tmp", Some(3));
        let all = lists(&["*.tmp", "**/.obsidian/workspace.json"]);
        let here = lists(&["/notes/video/"]);
        let lists = Lists {
            all: &all,
            here: &here,
        };
        let shown = |dir: &str, scope: Scope| {
            listing
                .level(dir, &lists, scope)
                .unwrap()
                .rows
                .into_iter()
                .map(|r| (r.name, r.excluded, r.locked, r.files, r.size))
                .collect::<Vec<_>>()
        };
        let row = |name: &str, excluded, locked, files, size| {
            (name.to_owned(), excluded, locked, files, size)
        };
        assert_eq!(
            shown("", Scope::All),
            [
                row(".obsidian", false, false, 1, 2),
                row("notes", false, false, 2, 11),
                row("c.tmp", true, false, 1, 3),
            ]
        );
        assert_eq!(
            shown("notes", Scope::Here),
            [
                row("video", true, false, 1, 10),
                row("a.md", false, false, 1, 1),
            ]
        );
        // under what is left out, and what all devices leave out: not chosen here
        assert_eq!(
            shown("notes/video", Scope::Here),
            [row("b.mp4", true, true, 1, 10)]
        );
        assert_eq!(shown("", Scope::Here)[2], row("c.tmp", true, true, 1, 3));
        let both = Excludes::new(&all).unwrap().and_here(&here).unwrap();
        assert_eq!(listing.count(&both), ((3, 15), (1, 1)));
    }

    #[test]
    fn a_row_is_turned_round_and_back() {
        let mut listing = Listing::default();
        listing.insert("a/x.tmp", Some(1));
        listing.insert("a/y.md", Some(1));
        let empty = Vec::new();
        for scope in [Scope::All, Scope::Here] {
            let mut list = lists(&["*.tmp"]);
            // out by a pattern of the list: brought back with `!`; left out again without a line more
            for (name, after) in [
                ("x.tmp", &["*.tmp", "!/a/x.tmp"][..]),
                ("x.tmp", &["*.tmp"][..]),
                ("y.md", &["*.tmp", "/a/y.md"][..]),
                ("y.md", &["*.tmp"][..]),
            ] {
                let shown = match scope {
                    Scope::All => Lists {
                        all: &list,
                        here: &empty,
                    },
                    Scope::Here => Lists {
                        all: &empty,
                        here: &list,
                    },
                };
                let level = listing.level("a", &shown, scope).unwrap();
                let row = level.rows.into_iter().find(|r| r.name == name).unwrap();
                assert!(!row.locked, "{scope:?} {name}");
                list.retain(|l| *l != row.toggle.drop);
                list.extend(row.toggle.add);
                assert_eq!(list, after, "{scope:?} {name}");
            }
        }
    }
}
