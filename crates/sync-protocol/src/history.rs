//! What an entry of the history did, from the states of its paths before and after, and what taking
//! it back does. The server and the test server decide alike with this.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::api::RevertMode;
use crate::exclude::Excludes;
use crate::{
    path, rules, ChangeCounts, ChangeKind, ChangedFile, Content, Entry, EntryKind, FileAction,
};

/// A device's changes are added to the entry before when that is its own and was last added to
/// within this.
pub const APPEND_SYNC_MS: i64 = 5 * 60 * 1000;
/// The same for what is read from the share.
pub const APPEND_SHARE_MS: i64 = 60 * 1000;
/// For how long a large change is told to the devices.
pub const NOTICE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Whether a change of `kind` is added to the newest entry of the folder, of `last` kind, last
/// added to `age_ms` ago. `same_device`: both are one device's. An entry which was taken back is
/// never added to.
pub fn appends(
    kind: ChangeKind,
    last: ChangeKind,
    same_device: bool,
    age_ms: i64,
    reverted: bool,
) -> bool {
    !reverted
        && kind == last
        && match kind {
            ChangeKind::Sync => same_device && age_ms <= APPEND_SYNC_MS,
            ChangeKind::Share => age_ms <= APPEND_SHARE_MS,
            _ => false,
        }
}

/// What one entry of the history did to one path: its state before the first change of the entry,
/// and after the last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    /// None: nothing was there.
    pub was: Option<Entry>,
    /// A deletion record: nothing is there after it.
    pub became: Entry,
    /// The last file which was there between the two, and is neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passed: Option<Content>,
}

impl Item {
    pub fn new(was: Option<Entry>, became: Entry) -> Self {
        Self {
            path: became.path.clone(),
            was,
            became,
            passed: None,
        }
    }

    /// A later change of the same entry of the history.
    pub fn then(&mut self, became: Entry) {
        if self.became.kind == EntryKind::File {
            self.passed = self.became.content.take();
        }
        self.became = became;
    }
}

/// One thing to do when entries are taken back, in the order of [`plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Take away the file which is there (`current`).
    RemoveFile(Entry),
    /// Take away the folder which is there, if nothing is left in it.
    RemoveDir(Entry),
    MakeDir(String),
    Write(String, Content),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// The files which the steps put back.
    pub reverted: u64,
    /// The files left as they are because they changed since.
    pub skipped: u64,
    /// The files which the steps take away, their content at no other path.
    pub removed: u64,
    /// Of [`RevertMode::File`]: 1 when the file changed again after the entry.
    pub later: u64,
}

fn live(entry: Option<&Entry>) -> Option<&Entry> {
    entry.filter(|e| e.is_live())
}

fn file(entry: Option<&Entry>) -> Option<&Content> {
    live(entry)
        .filter(|e| e.kind == EntryKind::File)
        .and_then(|e| e.content.as_ref())
}

fn is_dir(entry: Option<&Entry>) -> bool {
    live(entry).is_some_and(|e| e.kind == EntryKind::Dir)
}

/// Whether two states of a path hold the same.
fn same(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    let data = |e: &Entry| {
        (
            e.kind,
            e.content.as_ref().map(|c| (c.hash.clone(), c.executable)),
        )
    };
    live(a).map(data) == live(b).map(data)
}

/// The files of an entry of the history, by path: what it did in the end, with moves paired. A path
/// which it left as it was is not among them, and a folder only when none of the others is below it.
///
/// A file which came and went within the entry is listed as deleted, without a content before or
/// after: it is reached through the path's versions.
pub fn files(items: &[Item]) -> Vec<ChangedFile> {
    let changed = |path: &str, action, before, after| ChangedFile {
        path: path.to_owned(),
        action,
        dir: false,
        from: None,
        before,
        after,
    };
    let mut found: BTreeMap<String, ChangedFile> = BTreeMap::new();
    let mut dirs = Vec::new();
    let mut came_and_went = Vec::new();
    for item in items {
        let (was, became) = (item.was.as_ref(), Some(&item.became));
        let (before, after) = (file(was).cloned(), file(became).cloned());
        if let (None, None, Some(passed)) = (&before, &after, &item.passed) {
            if !is_dir(was) && !is_dir(became) {
                came_and_went.push((item.path.clone(), passed.hash.clone()));
                continue;
            }
        }
        if same(was, became) {
            continue;
        }
        let action = match (&before, &after) {
            (None, Some(_)) => FileAction::Added,
            (Some(_), None) => FileAction::Deleted,
            (Some(_), Some(_)) => FileAction::Changed,
            (None, None) => {
                let action = if is_dir(became) {
                    FileAction::Added
                } else {
                    FileAction::Deleted
                };
                dirs.push((item.path.clone(), action));
                continue;
            }
        };
        found.insert(
            item.path.clone(),
            changed(&item.path, action, before, after),
        );
    }
    let of = |action: FileAction| -> Vec<(String, String)> {
        found
            .values()
            .filter(|f| f.action == action)
            .filter_map(|f| {
                let content = f.before.as_ref().or(f.after.as_ref())?;
                Some((f.path.clone(), content.hash.clone()))
            })
            .collect()
    };
    let (deleted, added) = (of(FileAction::Deleted), of(FileAction::Added));
    let pairs = rules::moves(
        deleted.iter().map(|d| d.1.as_str()),
        added.iter().map(|a| a.1.as_str()),
    );
    for ((old, _), pair) in deleted.iter().zip(pairs) {
        let Some((new, _)) = pair.and_then(|at| added.get(at)) else {
            continue;
        };
        let before = found.remove(old).and_then(|f| f.before);
        if let Some(moved) = found.get_mut(new) {
            moved.action = FileAction::Moved;
            moved.from = Some(old.clone());
            moved.before = before;
        }
    }
    // one whose content went on under another name was renamed on the way: not listed
    let went_on: BTreeSet<&str> = found
        .values()
        .filter_map(|f| f.after.as_ref().map(|c| c.hash.as_str()))
        .collect();
    let gone: Vec<String> = came_and_went
        .into_iter()
        .filter(|(_, hash)| !went_on.contains(hash.as_str()))
        .map(|(path, _)| path)
        .collect();
    for path in gone {
        let listed = changed(&path, FileAction::Deleted, None, None);
        found.insert(path, listed);
    }
    // a folder which came or went with files is not listed by itself
    let covered: BTreeSet<&str> = found
        .values()
        .flat_map(|f| [Some(f.path.as_str()), f.from.as_deref()])
        .flatten()
        .flat_map(path::ancestors)
        .collect();
    let empty: Vec<(String, FileAction)> = dirs
        .into_iter()
        .filter(|(dir, _)| !covered.contains(dir.as_str()))
        .collect();
    for (dir, action) in empty {
        let mut listed = changed(&dir, action, None, None);
        listed.dir = true;
        found.entry(dir).or_insert(listed);
    }
    found.into_values().collect()
}

/// What the list of the history says about an entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub counts: ChangeCounts,
    /// The first path, and how many there are.
    pub path: String,
    pub files: u64,
    /// Whether it deleted and rewrote enough to be told to the devices.
    pub large: bool,
}

pub fn summary(items: &[Item]) -> Summary {
    let files = files(items);
    let mut counts = ChangeCounts::default();
    // what "undo" can bring back
    let mut replaced = 0;
    for file in &files {
        match file.action {
            FileAction::Added => counts.added += 1,
            FileAction::Changed => counts.changed += 1,
            FileAction::Deleted => counts.deleted += 1,
            FileAction::Moved => counts.moved += 1,
            FileAction::Unknown => {}
        }
        let lost = matches!(file.action, FileAction::Changed | FileAction::Deleted);
        replaced += u64::from(lost && file.before.is_some());
    }
    Summary {
        counts,
        path: files.first().map(|f| f.path.clone()).unwrap_or_default(),
        files: files.len() as u64,
        large: replaced >= rules::LARGE_CHANGE,
    }
}

/// Whether an entry of this kind is told to the devices when it is large. What a device sends is
/// told send by send, as one entry may hold several sends; an entry none of whose sends is large
/// (`large_send`) is told by what it did as a whole. What takes one entry or one file back is not
/// told: it is what a person just asked for.
pub fn told(kind: ChangeKind, large_send: bool) -> bool {
    match kind {
        ChangeKind::Share | ChangeKind::Point => true,
        ChangeKind::Sync => !large_send,
        _ => false,
    }
}

/// What taking entries back does.
///
/// `items`: those of the entry; for [`RevertMode::Point`], for each path the item of the first
/// entry after it which has the path. `only`: the path of [`RevertMode::File`]. `current`: the live
/// entries of the folder now, at least of the items' paths. `excludes`: the folder's list; a path
/// which it leaves out stays as it is, as excluding never deletes.
pub fn plan(
    mode: RevertMode,
    only: Option<&str>,
    items: &[Item],
    current: &BTreeMap<String, Entry>,
    excludes: &Excludes,
) -> Plan {
    // left out as what it was, became or is now
    let left_out = |item: &Item| {
        let states = [
            item.was.as_ref(),
            Some(&item.became),
            current.get(&item.path),
        ];
        states
            .into_iter()
            .filter_map(live)
            .any(|e| excludes.is_excluded(&item.path, e.kind == EntryKind::Dir))
    };
    let items: Vec<Item> = items.iter().filter(|i| !left_out(i)).cloned().collect();
    let items = items.as_slice();
    let by_path: BTreeMap<&str, &Item> = items.iter().map(|i| (i.path.as_str(), i)).collect();
    let was = |path: &str| by_path.get(path).and_then(|i| i.was.as_ref());
    // it is not yet as it was
    let differs = |path: &str| !same(current.get(path), was(path));
    // nothing changed it since the entry
    let untouched = |path: &str| {
        by_path
            .get(path)
            .is_some_and(|i| same(current.get(path), Some(&i.became)))
    };
    let folder = |item: &Item| is_dir(item.was.as_ref()) || is_dir(Some(&item.became));
    let paths = |file: &ChangedFile| -> Vec<String> {
        file.from.iter().chain([&file.path]).cloned().collect()
    };
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let mut plan = Plan::default();
    match mode {
        RevertMode::Undo => {
            for file in files(items) {
                let todo: Vec<String> = paths(&file).into_iter().filter(|p| differs(p)).collect();
                if todo.is_empty() {
                    continue;
                }
                if todo.iter().all(|p| untouched(p)) {
                    plan.reverted += 1;
                    wanted.extend(todo);
                } else {
                    plan.skipped += 1;
                }
            }
            // the folders which came or went with those files
            wanted.extend(
                items
                    .iter()
                    .filter(|i| folder(i) && differs(&i.path) && untouched(&i.path))
                    .map(|i| i.path.clone()),
            );
        }
        RevertMode::Point => {
            let todo: Vec<&Item> = items.iter().filter(|i| differs(&i.path)).collect();
            let files = todo.iter().filter(|i| !folder(i)).count();
            plan.reverted = if files > 0 { files } else { todo.len() } as u64;
            wanted.extend(todo.into_iter().map(|i| i.path.clone()));
        }
        RevertMode::File => {
            let chosen = files(items)
                .into_iter()
                .find(|f| only.is_some_and(|p| f.path == p || f.from.as_deref() == Some(p)));
            if let Some(file) = chosen {
                let todo: Vec<String> = paths(&file).into_iter().filter(|p| differs(p)).collect();
                plan.reverted = u64::from(!todo.is_empty());
                plan.later = u64::from(!todo.iter().all(|p| untouched(p)));
                wanted.extend(todo);
            }
        }
    }

    let (mut remove_files, mut remove_dirs) = (Vec::new(), Vec::new());
    let (mut make_dirs, mut writes) = (Vec::new(), Vec::new());
    // by path: a folder comes before what is in it
    for path in wanted {
        let target = was(&path);
        let now = live(current.get(&path));
        if let Some(now) = now {
            if now.kind == EntryKind::File && file(target).is_none() {
                remove_files.push(Step::RemoveFile(now.clone()));
            } else if now.kind == EntryKind::Dir && !is_dir(target) {
                remove_dirs.push(Step::RemoveDir(now.clone()));
            }
        }
        if let Some(content) = file(target) {
            writes.push(Step::Write(path, content.clone()));
        } else if is_dir(target) && !is_dir(now) {
            make_dirs.push(Step::MakeDir(path));
        }
    }
    plan.removed = gone(&remove_files, &writes);
    // the deepest first
    remove_dirs.reverse();
    plan.steps = [remove_files, remove_dirs, make_dirs, writes].concat();
    plan
}

/// The files which are taken away and whose content no step writes elsewhere: a move which goes
/// back removes nothing.
fn gone(removals: &[Step], writes: &[Step]) -> u64 {
    let mut written: BTreeMap<&str, u64> = BTreeMap::new();
    for step in writes {
        if let Step::Write(_, content) = step {
            *written.entry(&content.hash).or_default() += 1;
        }
    }
    let mut gone = 0;
    for step in removals {
        let Step::RemoveFile(entry) = step else {
            continue;
        };
        let elsewhere = entry
            .content
            .as_ref()
            .and_then(|c| written.get_mut(c.hash.as_str()));
        match elsewhere {
            Some(left) if *left > 0 => *left -= 1,
            _ => gone += 1,
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Author, Via};

    /// `None`: nothing; `Some("")`: a folder; else a file with this content.
    fn entry(path: &str, state: Option<&str>) -> Entry {
        let kind = match state {
            None => EntryKind::Deleted,
            Some("") => EntryKind::Dir,
            Some(_) => EntryKind::File,
        };
        Entry {
            path: path.into(),
            kind,
            content: state.filter(|s| !s.is_empty()).map(|hash| Content {
                hash: hash.into(),
                size: 1,
                executable: false,
                modified_ms: 0,
                edited_ms: None,
            }),
            version: format!("{path}:{state:?}"),
            seq: 0,
            at_ms: 0,
            author: Author {
                device: "a".into(),
                user: String::new(),
                via: Via::Device,
            },
        }
    }

    fn item(path: &str, was: Option<&str>, became: Option<&str>) -> Item {
        Item::new(
            was.map(|state| entry(path, Some(state))),
            entry(path, became),
        )
    }

    fn current(files: &[(&str, &str)]) -> BTreeMap<String, Entry> {
        files
            .iter()
            .map(|(path, state)| ((*path).to_owned(), entry(path, Some(state))))
            .collect()
    }

    /// [`super::plan`] of a folder which leaves nothing out.
    fn plan(
        mode: RevertMode,
        only: Option<&str>,
        items: &[Item],
        current: &BTreeMap<String, Entry>,
    ) -> Plan {
        let nothing = Excludes::new::<&str>(&[]).unwrap();
        super::plan(mode, only, items, current, &nothing)
    }

    fn listed(items: &[Item]) -> Vec<(String, FileAction)> {
        files(items)
            .into_iter()
            .map(|f| (f.path, f.action))
            .collect()
    }

    #[test]
    fn what_an_entry_did() {
        use FileAction::{Added, Changed, Deleted, Moved};
        let items = [
            item("add", None, Some("1")),
            item("back", Some("2"), Some("2")),
            item("change", Some("3"), Some("4")),
            item("delete", Some("5"), None),
            item("dir", None, Some("")),
            item("dir/new", None, Some("6")),
            item("empty", None, Some("")),
            item("moved/from", Some("7"), None),
            item("to", None, Some("7")),
            item("came and went", None, None),
        ];
        let expected = [
            ("add", Added),
            ("change", Changed),
            ("delete", Deleted),
            ("dir/new", Added),
            ("empty", Added),
            ("to", Moved),
        ];
        let expected: Vec<(String, FileAction)> = expected
            .into_iter()
            .map(|(p, a)| (p.to_owned(), a))
            .collect();
        assert_eq!(listed(&items), expected);
        let moved = files(&items).pop().unwrap();
        assert_eq!(moved.from.as_deref(), Some("moved/from"));
        let summary = summary(&items);
        let counts = summary.counts;
        assert_eq!(
            (counts.added, counts.changed, counts.deleted, counts.moved),
            (3, 1, 1, 1)
        );
        assert_eq!((summary.path.as_str(), summary.files), ("add", 6));
        assert!(!summary.large);
    }

    #[test]
    fn what_came_and_went_is_listed_and_cannot_be_brought_back() {
        let mut gone = item("gone", None, Some("1"));
        gone.then(entry("gone", None));
        let mut renamed = item("old", None, Some("2"));
        renamed.then(entry("old", None));
        let items = [gone, renamed, item("new", None, Some("2"))];
        assert_eq!(
            listed(&items),
            [
                ("gone".to_owned(), FileAction::Deleted),
                ("new".to_owned(), FileAction::Added),
            ]
        );
        let plan = plan(RevertMode::File, Some("gone"), &items, &BTreeMap::new());
        assert!(plan.steps.is_empty());

        // many of them are not a large change: nothing would come back
        let many: Vec<Item> = (0..40)
            .map(|n| {
                let path = format!("f{n}");
                let mut item = item(&path, None, Some("1"));
                item.then(entry(&path, None));
                item
            })
            .collect();
        assert!(!summary(&many).large);
    }

    #[test]
    fn which_changes_are_one_entry() {
        use ChangeKind::{Share, Sync, Undo};
        assert!(appends(Sync, Sync, true, APPEND_SYNC_MS, false));
        assert!(!appends(Sync, Sync, true, APPEND_SYNC_MS + 1, false));
        assert!(!appends(Sync, Sync, false, 0, false));
        assert!(!appends(Sync, Share, true, 0, false));
        assert!(!appends(Sync, Sync, true, 0, true));
        assert!(appends(Share, Share, false, APPEND_SHARE_MS, false));
        assert!(!appends(Share, Share, false, APPEND_SHARE_MS + 1, false));
        assert!(!appends(Undo, Undo, true, 0, false));
    }

    #[test]
    fn an_undo_leaves_what_changed_since() {
        let items = [
            item("d", None, Some("")),
            item("d/added", None, Some("1")),
            item("changed", Some("2"), Some("3")),
            item("edited", Some("4"), Some("5")),
            item("deleted", Some("6"), None),
            item("old", Some("7"), None),
            item("new", None, Some("7")),
        ];
        let now = current(&[
            ("d", ""),
            ("d/added", "1"),
            ("changed", "3"),
            ("edited", "later"),
            // the file which was moved there is edited since
            ("new", "later"),
        ]);
        let plan = plan(RevertMode::Undo, None, &items, &now);
        assert_eq!((plan.reverted, plan.skipped), (3, 2));
        let content = |hash: &str| entry("x", Some(hash)).content.unwrap();
        assert_eq!(
            plan.steps,
            [
                Step::RemoveFile(now["d/added"].clone()),
                Step::RemoveDir(now["d"].clone()),
                Step::Write("changed".into(), content("2")),
                Step::Write("deleted".into(), content("6")),
            ]
        );
    }

    #[test]
    fn a_point_and_a_file_are_put_back_whatever_happened_since() {
        let items = [
            item("a", Some("1"), Some("2")),
            item("b", None, Some("3")),
            item("c", Some("4"), Some("5")),
        ];
        let now = current(&[("a", "later"), ("b", "3"), ("c", "4")]);
        let point = plan(RevertMode::Point, None, &items, &now);
        assert_eq!((point.reverted, point.skipped), (2, 0));
        assert_eq!(point.steps.len(), 2);

        let one = plan(RevertMode::File, Some("a"), &items, &now);
        assert_eq!((one.reverted, one.steps.len()), (1, 1));
        // nothing to do
        let none = plan(RevertMode::File, Some("c"), &items, &now);
        assert_eq!((none.reverted, none.steps.len()), (0, 0));
    }

    #[test]
    fn what_would_be_taken_away_is_counted() {
        let items = [
            item("added", None, Some("1")),
            item("old", Some("2"), None),
            item("new", None, Some("2")),
        ];
        let now = current(&[("added", "1"), ("new", "2")]);
        // a move which goes back takes nothing away
        let undo = plan(RevertMode::Undo, None, &items, &now);
        assert_eq!((undo.reverted, undo.removed, undo.later), (2, 1, 0));
        let one = plan(RevertMode::File, Some("new"), &items, &now);
        assert_eq!((one.reverted, one.removed, one.later), (1, 0, 0));

        // written since: what was written goes
        let now = current(&[("added", "since"), ("new", "since")]);
        let one = plan(RevertMode::File, Some("added"), &items, &now);
        assert_eq!((one.reverted, one.removed, one.later), (1, 1, 1));
        let one = plan(RevertMode::File, Some("new"), &items, &now);
        assert_eq!((one.reverted, one.removed, one.later), (1, 1, 1));

        // overwritten, not taken away
        let items = [item("a", Some("1"), Some("2"))];
        let one = plan(RevertMode::File, Some("a"), &items, &current(&[("a", "3")]));
        assert_eq!((one.reverted, one.removed, one.later), (1, 0, 1));
    }

    #[test]
    fn what_is_left_out_is_not_touched() {
        let items = [
            item("a", Some("1"), Some("2")),
            item("private", None, Some("")),
            item("private/diary", None, Some("3")),
            item("private/old", Some("4"), None),
            item("x.tmp", None, Some("5")),
        ];
        let now = current(&[
            ("a", "2"),
            ("private", ""),
            ("private/diary", "3"),
            ("x.tmp", "5"),
        ]);
        let excludes = Excludes::new(&["private/", "*.tmp"]).unwrap();
        for (mode, only) in [
            (RevertMode::Undo, None),
            (RevertMode::Point, None),
            (RevertMode::File, Some("a")),
        ] {
            let plan = super::plan(mode, only, &items, &now, &excludes);
            assert_eq!((plan.reverted, plan.removed), (1, 0), "{mode:?}");
            assert!(
                matches!(plan.steps.as_slice(), [Step::Write(path, _)] if path == "a"),
                "{mode:?}: {:?}",
                plan.steps
            );
        }
        let one = super::plan(
            RevertMode::File,
            Some("private/diary"),
            &items,
            &now,
            &excludes,
        );
        assert_eq!((one.reverted, one.steps.len()), (0, 0));
    }

    #[test]
    fn an_entry_without_a_large_send_is_told_as_a_whole() {
        use ChangeKind::{File, Point, Share, Sync, Undo};
        assert!(told(Sync, false) && !told(Sync, true));
        assert!(told(Share, false) && told(Point, false));
        assert!(!told(Undo, false) && !told(File, false));
    }

    #[test]
    fn a_file_and_a_folder_swap_back() {
        let items = [
            item("x", Some("1"), Some("")),
            item("y", Some(""), Some("2")),
        ];
        let now = current(&[("x", ""), ("y", "2")]);
        let plan = plan(RevertMode::Undo, None, &items, &now);
        let content = entry("x", Some("1")).content.unwrap();
        assert_eq!(
            plan.steps,
            [
                Step::RemoveFile(now["y"].clone()),
                Step::RemoveDir(now["x"].clone()),
                Step::MakeDir("y".into()),
                Step::Write("x".into(), content),
            ]
        );
    }
}
