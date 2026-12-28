//! The files of a sync folder as a tree, to choose what is not synchronised: this device's and the server's together.
//! A list is in gitignore syntax, with conditions on the device before some lines
//! ([`pinohub_sync_core::protocol::exclude::conditions`]). Files are chosen for all devices or under one condition:
//! choosing a file or a folder adds the line which is exactly it, and choosing it back takes that line away or, where
//! another line of the same condition matches too, adds the `!` of it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use pinohub_sync_core::protocol::exclude::{conditions, ExcludeError, Excludes};
use pinohub_sync_core::protocol::path as names;
use serde::Serialize;

use conditions::{Condition, Rule, Term};

/// The word the screen has for 「このデバイス」, among conditions.
pub(crate) const OWN: &str = "self";

/// Under which condition files are being chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Selection {
    /// 「すべて」: the lines without a condition.
    All,
    /// 「このデバイス」: the lines of its name, and its own list until that is moved there.
    Own,
    Of(Condition),
}

impl Selection {
    /// `""`, [`OWN`] or a condition as it is written.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "" => Some(Self::All),
            OWN => Some(Self::Own),
            text => Condition::parse(text).map(Self::Of),
        }
    }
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
    /// Not synchronised, by the lines of all devices or of the chosen condition.
    pub excluded: bool,
    /// Excluded by a folder above it, or under a condition by the lines of all devices: not to be chosen here.
    pub locked: bool,
    /// The other conditions under which it is not synchronised ([`OWN`]: this device).
    pub tags: Vec<String>,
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
    /// The folder's.
    pub all: &'a [String],
    /// This device's own, until it is moved into the folder's.
    pub here: &'a [String],
    /// The condition of this device's name, when there is one.
    pub own: Option<&'a Condition>,
}

/// The lines of one condition, as a matcher of nothing else.
fn matcher<S: AsRef<str>>(patterns: &[S]) -> Result<Excludes, ExcludeError> {
    Excludes::new::<&str>(&[])?.and_here(patterns)
}

/// The key of a condition among the matchers and the tags.
fn key_of(condition: &Condition, own: Option<&Condition>) -> String {
    if own.is_some_and(|own| own.same(condition)) {
        OWN.to_owned()
    } else {
        condition.to_string()
    }
}

impl Lists<'_> {
    /// What the lines without a condition leave out, and the lines of each condition by its key.
    fn matchers(&self) -> Result<(Excludes, Vec<(String, Excludes)>), ExcludeError> {
        let mut groups: Vec<(Option<Condition>, String, Vec<String>)> = Vec::new();
        for Rule {
            condition, pattern, ..
        } in conditions::rules(self.all)
        {
            let Some(condition) = condition else {
                continue;
            };
            let found = groups
                .iter_mut()
                .find(|(of, ..)| of.as_ref().is_some_and(|of| of.same(&condition)));
            match found {
                Some((.., patterns)) => patterns.push(pattern),
                None => {
                    let key = key_of(&condition, self.own);
                    groups.push((Some(condition), key, vec![pattern]));
                }
            }
        }
        if !self.here.is_empty() {
            match groups.iter_mut().find(|(_, key, _)| key == OWN) {
                Some((.., patterns)) => patterns.extend(self.here.iter().cloned()),
                None => groups.push((None, OWN.to_owned(), self.here.to_vec())),
            }
        }
        let groups = groups
            .into_iter()
            .map(|(_, key, patterns)| Ok((key, matcher(&patterns)?)))
            .collect::<Result<_, ExcludeError>>()?;
        Ok((Excludes::new(self.all)?, groups))
    }
}

/// `list` with the path turned round (`excluded` now) among the lines of `condition` (None: those
/// for all devices).
pub(crate) fn turn(
    list: &[String],
    condition: Option<&Condition>,
    path: &str,
    dir: bool,
    excluded: bool,
) -> Result<Vec<String>, ExcludeError> {
    let own = line(path, dir);
    let not = format!("!{own}");
    // Leaving out: the line, unless its `!` was all that kept the path. The other way round alike
    let (drop, add) = if excluded { (own, not) } else { (not, own) };
    let of = |list: &[String]| -> Vec<Rule> {
        conditions::rules(list)
            .into_iter()
            .filter(|rule| match (condition, &rule.condition) {
                (None, None) => true,
                (Some(wanted), Some(of)) => wanted.same(of),
                _ => false,
            })
            .collect()
    };
    let dropped: BTreeSet<usize> = of(list)
        .iter()
        .filter(|rule| rule.pattern == drop)
        .map(|rule| rule.index)
        .collect();
    let mut next = list.to_vec();
    conditions::remove(&mut next, &dropped);
    let still = if dropped.is_empty() {
        true
    } else {
        let patterns: Vec<String> = of(&next).into_iter().map(|rule| rule.pattern).collect();
        let left = match condition {
            Some(_) => matcher(&patterns)?,
            None => Excludes::new(&patterns)?,
        };
        left.is_excluded(path, dir) == excluded
    };
    if still {
        conditions::add(&mut next, condition, &add);
    }
    Ok(next)
}

/// The conditions of a list which the screen does not offer by itself, as they are written.
pub(crate) fn other_conditions(list: &[String], own: Option<&Condition>) -> Vec<String> {
    let offered = |condition: &Condition| {
        !condition.not
            && matches!(
                condition.any.as_slice(),
                [Term::Desktop | Term::Mobile | Term::Android | Term::Windows | Term::Linux]
            )
    };
    conditions::conditions(list)
        .into_iter()
        .filter(|c| c.is_known() && !offered(c) && !own.is_some_and(|own| own.same(c)))
        .map(|c| c.to_string())
        .collect()
}

/// The device names which the conditions of a list name, each once.
pub(crate) fn device_names(list: &[String]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for condition in conditions::conditions(list) {
        for name in condition.names() {
            if !found.iter().any(|known| known.eq_ignore_ascii_case(name)) {
                found.push(name.to_owned());
            }
        }
    }
    found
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
    pub fn level(
        &self,
        dir: &str,
        lists: &Lists,
        selection: &Selection,
    ) -> Result<Level, ExcludeError> {
        let (always, groups) = lists.matchers()?;
        let chosen = match selection {
            Selection::All => None,
            Selection::Own => Some(OWN.to_owned()),
            Selection::Of(condition) => Some(key_of(condition, lists.own)),
        };
        let own_lines = groups
            .iter()
            .find(|(key, _)| Some(key) == chosen.as_ref())
            .map(|(_, matcher)| matcher);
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
            let by_all = always.is_excluded(path, is_dir);
            let chosen_leaves = |p: &str, d: bool| own_lines.is_some_and(|m| m.is_excluded(p, d));
            let excluded = by_all || chosen_leaves(path, is_dir);
            let locked = (chosen.is_some() && by_all)
                || names::ancestors(path).any(|above| match chosen {
                    Some(_) => chosen_leaves(above, true),
                    None => always.is_excluded(above, true),
                });
            let tags = groups
                .iter()
                .filter(|(key, matcher)| {
                    !by_all && Some(key) != chosen.as_ref() && matcher.is_excluded(path, is_dir)
                })
                .map(|(key, _)| key.clone())
                .collect();
            rows.push(Row {
                name: name.to_owned(),
                path: path.clone(),
                dir: is_dir,
                size,
                files,
                excluded,
                locked,
                tags,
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

    fn selection(text: &str) -> Selection {
        Selection::parse(text).expect(text)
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
    fn a_level_says_what_is_left_out_under_which_condition() {
        let mut listing = Listing::default();
        listing.insert("notes/a.md", Some(1));
        listing.insert("notes/video/b.mp4", Some(10));
        listing.insert(".obsidian/workspace.json", Some(2));
        listing.insert("c.tmp", Some(3));
        let all = lists(&[
            "*.tmp",
            "**/.obsidian/workspace.json",
            "android: a.md",
            "@Desk: /notes/video/",
        ]);
        let here = lists(&["/.obsidian/"]);
        let desk = Condition::device("desk");
        let lists = Lists {
            all: &all,
            here: &here,
            own: Some(&desk),
        };
        let shown = |dir: &str, of: &str| {
            listing
                .level(dir, &lists, &selection(of))
                .unwrap()
                .rows
                .into_iter()
                .map(|r| (r.name, r.excluded, r.locked, r.tags.join(" ")))
                .collect::<Vec<_>>()
        };
        let row = |name: &str, excluded, locked, tags: &str| {
            (name.to_owned(), excluded, locked, tags.to_owned())
        };
        assert_eq!(
            shown("", ""),
            [
                row(".obsidian", false, false, "self"),
                row("notes", false, false, ""),
                row("c.tmp", true, false, ""),
            ]
        );
        assert_eq!(
            shown("notes", ""),
            [
                row("video", false, false, "self"),
                row("a.md", false, false, "android"),
            ]
        );
        // this device's: the lines of its name and what is still in its own list
        assert_eq!(shown("", "self")[0], row(".obsidian", true, false, ""));
        assert_eq!(shown("", "@desk")[0], row(".obsidian", true, false, ""));
        assert_eq!(
            shown("notes", "self"),
            [
                row("video", true, false, ""),
                row("a.md", false, false, "android"),
            ]
        );
        assert_eq!(shown("notes", "android")[1], row("a.md", true, false, ""));
        // under what is left out, and what all devices leave out: not chosen here
        assert_eq!(shown("notes/video", "self"), [row("b.mp4", true, true, "")]);
        assert_eq!(shown("", "android")[2], row("c.tmp", true, true, ""));
    }

    #[test]
    fn a_row_is_turned_round_and_back() {
        let mut listing = Listing::default();
        listing.insert("a/x.tmp", Some(1));
        listing.insert("a/y.md", Some(1));
        for (of, start, steps) in [
            (
                "",
                vec!["*.tmp"],
                vec![
                    ("x.tmp", vec!["*.tmp", "!/a/x.tmp"]),
                    ("x.tmp", vec!["*.tmp"]),
                    ("y.md", vec!["*.tmp", "/a/y.md"]),
                    ("y.md", vec!["*.tmp"]),
                ],
            ),
            (
                "android",
                vec!["/b", "android: *.tmp"],
                vec![
                    ("x.tmp", vec!["/b", "android: *.tmp", "android: !/a/x.tmp"]),
                    ("x.tmp", vec!["/b", "android: *.tmp"]),
                ],
            ),
            (
                "android",
                vec!["/b", "android:", "  /c"],
                vec![
                    ("y.md", vec!["/b", "android:", "  /c", "  /a/y.md"]),
                    ("y.md", vec!["/b", "android:", "  /c"]),
                ],
            ),
        ] {
            let selection = selection(of);
            let condition = match &selection {
                Selection::Of(condition) => Some(condition.clone()),
                _ => None,
            };
            let mut list = lists(&start);
            for (name, after) in steps {
                let shown = Lists {
                    all: &list,
                    here: &[],
                    own: None,
                };
                let level = listing.level("a", &shown, &selection).unwrap();
                let row = level.rows.into_iter().find(|r| r.name == name).unwrap();
                assert!(!row.locked, "{of} {name}");
                let path = format!("a/{name}");
                list = turn(&list, condition.as_ref(), &path, false, row.excluded).unwrap();
                assert_eq!(list, after, "{of} {name}");
            }
        }
    }

    #[test]
    fn conditions_to_offer_and_names() {
        let list = lists(&[
            "android: a",
            "not android: b",
            "@Desk: c",
            "@phone, linux: d",
            "windows: e",
            "ios: f",
        ]);
        let desk = Condition::device("desk");
        assert_eq!(
            other_conditions(&list, Some(&desk)),
            ["not android", "@phone, linux"]
        );
        assert_eq!(device_names(&list), ["Desk", "phone"]);
    }
}
