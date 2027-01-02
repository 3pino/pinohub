//! The decisions which the server and the devices have to make alike.

use std::collections::{HashMap, VecDeque};

use crate::path;
use crate::{ConflictPolicy, DeviceStatus};

/// Within what two times of a file count as the same.
pub const TIME_TOLERANCE_MS: i64 = 2_000;

/// A device which said that it is synchronising is not taken to be, after this long without a word.
pub const SYNCING_STALE_MS: i64 = 10 * 60 * 1000;

/// `age_ms`: since the device last said. `pending`: the files changed on the server since.
pub fn device_status(paused: bool, syncing: bool, age_ms: i64, pending: u64) -> DeviceStatus {
    if paused {
        DeviceStatus::Paused
    } else if syncing && age_ms <= SYNCING_STALE_MS {
        DeviceStatus::Syncing
    } else if pending == 0 {
        DeviceStatus::Latest
    } else {
        DeviceStatus::Behind
    }
}

/// Whether a change leaves the folder without a file: the only change which waits for a person
/// before it is made. However many files are deleted or rewritten otherwise, it is applied, and
/// the history brings them back.
///
/// `total`: the files before the change; `added` and `deleted`: those it adds and deletes (a move
/// is one of each).
pub fn empties(total: u64, added: u64, deleted: u64) -> bool {
    deleted > 0 && total + added <= deleted
}

/// Pairs deletions with additions of the same content: a move or a rename. Returns for each
/// deletion the index of the addition it is paired with. Empty files never pair.
pub fn moves<'a>(
    deleted: impl IntoIterator<Item = &'a str>,
    added: impl IntoIterator<Item = &'a str>,
) -> Vec<Option<usize>> {
    let mut free: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (at, hash) in added.into_iter().enumerate() {
        free.entry(hash).or_default().push_back(at);
    }
    deleted
        .into_iter()
        .map(|hash| {
            if hash == crate::hash::EMPTY_HASH {
                return None;
            }
            free.get_mut(hash).and_then(VecDeque::pop_front)
        })
        .collect()
}

/// How long ago a local change was made, from the file's modification time, or None when that time
/// cannot be that of the change: it is later than when the change was seen, or earlier than when
/// the file was last the same as on the server (a copy which kept an old time). Both times and
/// `now_ms` are from the device's clock.
pub fn edit_age(
    modified_ms: i64,
    synced_ms: Option<i64>,
    seen_ms: i64,
    now_ms: i64,
) -> Option<u64> {
    if modified_ms > seen_ms.saturating_add(TIME_TOLERANCE_MS) {
        return None;
    }
    if synced_ms.is_some_and(|synced| modified_ms < synced.saturating_sub(TIME_TOLERANCE_MS)) {
        return None;
    }
    Some(now_ms.saturating_sub(modified_ms).max(0) as u64)
}

/// What is synchronised of a file's permissions: read, write and execute of the owner, the group
/// and the others. The owner can always read: a file which cannot be read is never looked at again.
pub fn synced_mode(mode: u32) -> u32 {
    (mode & 0o777) | 0o400
}

/// `mode` with the owner's execute permission as `executable`. Added for those who can read, as
/// for a new file; taken from all.
pub fn with_execute(mode: u32, executable: bool) -> u32 {
    if (mode & 0o100 != 0) == executable {
        mode
    } else if executable {
        mode | ((mode & 0o444) >> 2)
    } else {
        mode & !0o111
    }
}

/// The permissions of one content, as [`crate::Content`] has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub executable: bool,
    pub mode: Option<u32>,
}

/// The permissions which a content gets when it becomes current. A `mode` which is not given
/// keeps the current one, but for `executable`.
///
/// `base`: those of the version the change is based on, where that is not the current one: what
/// the change did not touch of them stays as it is now.
pub fn written(
    incoming: Permissions,
    base: Option<Permissions>,
    current: Option<Permissions>,
) -> Permissions {
    let mut executable = incoming.executable;
    if let (Some(base), Some(current)) = (base, current) {
        if executable == base.executable {
            executable = current.executable;
        }
    }
    let now = current.and_then(|c| c.mode);
    let mode = match incoming.mode.map(synced_mode) {
        Some(mode) => Some(match (base.and_then(|b| b.mode), now) {
            (Some(was), Some(now)) => {
                let changed = mode ^ was;
                (mode & changed) | (now & !changed)
            }
            _ => with_execute(mode, executable),
        }),
        None => now.map(|mode| with_execute(mode, executable)),
    };
    Permissions {
        executable: mode.map_or(executable, |mode| mode & 0o100 != 0),
        mode,
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Current<'a> {
    Dir {
        version: &'a str,
    },
    File {
        version: &'a str,
        hash: &'a str,
        executable: bool,
        mode: Option<u32>,
        edited_ms: Option<i64>,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Incoming<'a> {
    pub path: &'a str,
    pub hash: &'a str,
    pub executable: bool,
    pub mode: Option<u32>,
    pub base: Option<&'a str>,
    /// The hash of the content of the version `base`, if the server has that version.
    pub base_hash: Option<&'a str>,
    pub edited_ms: Option<i64>,
    /// A list of lines of 「アプリの設定」 ([`crate::app_settings::is_merged`]).
    pub merge: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutDecision {
    Unchanged,
    /// It becomes current; the old content stays in the history.
    Write,
    /// It is kept as a conflict (and in the history); the current content stays.
    KeepAsConflict,
    /// It is kept in the history only; the current content stays.
    KeepInHistory,
    /// A folder is there.
    Stale,
    /// Both sides changed a list of lines: what becomes current has the lines of both, without those which either
    /// removed ([`crate::lines::three_way`]).
    Merge,
}

pub fn decide_put(
    policy: ConflictPolicy,
    incoming: &Incoming<'_>,
    current: Option<Current<'_>>,
) -> PutDecision {
    match current {
        // Nothing to lose: also when the file was deleted since `base` (the change is kept).
        None => PutDecision::Write,
        Some(Current::Dir { .. }) => PutDecision::Stale,
        Some(Current::File {
            version,
            hash,
            executable,
            mode,
            edited_ms,
        }) => {
            let based = incoming.base == Some(version);
            if hash == incoming.hash {
                // without a mode, nothing is said of the others
                let same_mode = incoming.mode.is_none_or(|new| mode == Some(synced_mode(new)));
                return if executable == incoming.executable && same_mode {
                    PutDecision::Unchanged
                } else if based {
                    PutDecision::Write
                } else {
                    // the permissions alone, from one who has not seen the current version
                    PutDecision::KeepInHistory
                };
            }
            // Only the permission differs between what the change is based on and what is
            // current: the content did not change there.
            if based || incoming.base_hash == Some(hash) {
                return PutDecision::Write;
            }
            // Only the permission is brought, to a content which changed meanwhile.
            if incoming.base_hash == Some(incoming.hash) {
                return PutDecision::KeepInHistory;
            }
            // Both sides changed. Lines are merged, from nothing when what both started from is not known: lines
            // which one side removed may come back then, and none is lost.
            if incoming.merge {
                return PutDecision::Merge;
            }
            match policy {
                ConflictPolicy::Latest => match (incoming.edited_ms, edited_ms) {
                    (Some(new), Some(old)) if old > new => PutDecision::KeepInHistory,
                    // When a time is not known, the one which arrives later wins.
                    _ => PutDecision::Write,
                },
                // Obsidian's settings are not worth a person's choice. Content which is based on
                // no version may be an old copy: the current one stays.
                _ if path::is_obsidian_setting(incoming.path) => match incoming.base {
                    Some(_) => PutDecision::Write,
                    None => PutDecision::KeepInHistory,
                },
                _ => PutDecision::KeepAsConflict,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteDecision {
    Unchanged,
    Delete,
    /// The path changed since `base` (a change wins over a deletion), or the folder is not empty.
    Stale,
}

pub fn decide_delete(
    base: &str,
    current: Option<Current<'_>>,
    has_children: bool,
) -> DeleteDecision {
    match current {
        None => DeleteDecision::Unchanged,
        Some(Current::File { version, .. }) if version == base => DeleteDecision::Delete,
        Some(Current::Dir { version }) if version == base && !has_children => {
            DeleteDecision::Delete
        }
        Some(_) => DeleteDecision::Stale,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MkdirDecision {
    Unchanged,
    Create,
    /// A file is there.
    Stale,
}

pub fn decide_mkdir(current: Option<Current<'_>>) -> MkdirDecision {
    match current {
        None => MkdirDecision::Create,
        Some(Current::Dir { .. }) => MkdirDecision::Unchanged,
        Some(Current::File { .. }) => MkdirDecision::Stale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(version: &'static str, hash: &'static str, edited_ms: Option<i64>) -> Current<'static> {
        Current::File {
            version,
            hash,
            executable: false,
            mode: None,
            edited_ms,
        }
    }

    fn put(
        path: &'static str,
        base: Option<&'static str>,
        edited: Option<i64>,
    ) -> Incoming<'static> {
        Incoming {
            path,
            hash: "new",
            executable: false,
            mode: None,
            base,
            base_hash: None,
            edited_ms: edited,
            merge: false,
        }
    }

    #[test]
    fn changes_of_both_sides_to_a_list_are_merged() {
        for policy in [ConflictPolicy::Manual, ConflictPolicy::Latest] {
            let decide = |base_hash, hash, edited| {
                let incoming = Incoming {
                    base_hash,
                    hash,
                    merge: true,
                    ..put("a", Some("v1"), edited)
                };
                decide_put(policy, &incoming, Some(file("v2", "theirs", Some(5))))
            };
            assert_eq!(decide(Some("base"), "new", Some(1)), PutDecision::Merge);
            assert_eq!(decide(Some("base"), "new", Some(9)), PutDecision::Merge);
            assert_eq!(decide(Some("theirs"), "new", None), PutDecision::Write);
            assert_eq!(
                decide(Some("base"), "base", None),
                PutDecision::KeepInHistory
            );
            assert_eq!(decide(Some("base"), "theirs", None), PutDecision::Unchanged);
            assert_eq!(decide(None, "new", Some(1)), PutDecision::Merge);
            let unbased = Incoming {
                merge: true,
                ..put("a", None, Some(9))
            };
            assert_eq!(
                decide_put(policy, &unbased, Some(file("v2", "theirs", Some(5)))),
                PutDecision::Merge
            );
        }
    }

    #[test]
    fn a_put_on_the_version_it_is_based_on_is_written() {
        for policy in [ConflictPolicy::Manual, ConflictPolicy::Latest] {
            let d = |base, current| decide_put(policy, &put("a", base, None), current);
            assert_eq!(
                d(Some("v1"), Some(file("v1", "old", None))),
                PutDecision::Write
            );
            assert_eq!(d(None, None), PutDecision::Write);
            assert_eq!(d(Some("v1"), None), PutDecision::Write);
            assert_eq!(
                d(None, Some(file("v2", "new", None))),
                PutDecision::Unchanged
            );
            assert_eq!(
                d(None, Some(Current::Dir { version: "v" })),
                PutDecision::Stale
            );
        }
    }

    #[test]
    fn a_difference_of_the_permission_alone_is_no_conflict() {
        let executable = |version, hash| Current::File {
            version,
            hash,
            executable: true,
            mode: None,
            edited_ms: None,
        };
        for policy in [ConflictPolicy::Manual, ConflictPolicy::Latest] {
            let decide = |hash, base_hash, current| {
                let incoming = Incoming {
                    hash,
                    base_hash,
                    ..put("a", Some("v1"), Some(1))
                };
                decide_put(policy, &incoming, Some(current))
            };
            assert_eq!(
                decide("new", Some("old"), executable("v2", "old")),
                PutDecision::Write
            );
            assert_eq!(
                decide("old", Some("old"), executable("v2", "newer")),
                PutDecision::KeepInHistory
            );
            assert_eq!(
                decide("new", Some("old"), executable("v2", "new")),
                PutDecision::KeepInHistory
            );
        }
        let both = decide_put(
            ConflictPolicy::Manual,
            &Incoming {
                base_hash: Some("old"),
                ..put("a", Some("v1"), None)
            },
            Some(executable("v2", "other")),
        );
        assert_eq!(both, PutDecision::KeepAsConflict);
    }

    #[test]
    fn the_others_count_where_a_mode_is_given() {
        let current = || Current::File {
            version: "v2",
            hash: "new",
            executable: false,
            mode: Some(0o644),
            edited_ms: None,
        };
        let decide = |mode, base| {
            let incoming = Incoming {
                mode,
                ..put("a", base, None)
            };
            decide_put(ConflictPolicy::Manual, &incoming, Some(current()))
        };
        assert_eq!(decide(None, Some("v2")), PutDecision::Unchanged);
        assert_eq!(decide(Some(0o644), Some("v1")), PutDecision::Unchanged);
        assert_eq!(decide(Some(0o600), Some("v2")), PutDecision::Write);
        assert_eq!(decide(Some(0o600), Some("v1")), PutDecision::KeepInHistory);
    }

    #[test]
    fn permissions_which_are_written() {
        let of = |executable, mode| Permissions { executable, mode };
        let file = |mode: u32| of(mode & 0o100 != 0, Some(mode));
        // without a mode the current one stays, but for the execute permission
        assert_eq!(written(of(false, None), None, None), of(false, None));
        assert_eq!(written(of(false, None), None, Some(file(0o600))), file(0o600));
        assert_eq!(written(of(true, None), None, Some(file(0o640))), file(0o750));
        assert_eq!(written(of(false, None), None, Some(file(0o755))), file(0o644));
        // a given one becomes current, readable by the owner and without the bits beyond
        assert_eq!(written(file(0o4200), None, Some(file(0o755))), file(0o600));
        // based on an older version: what the change did not touch stays as it is now
        let older = written(file(0o664), Some(file(0o644)), Some(file(0o755)));
        assert_eq!(older, file(0o775));
        let older = written(file(0o600), Some(file(0o644)), Some(file(0o755)));
        assert_eq!(older, file(0o711));
        let stale = written(of(false, None), Some(of(false, None)), Some(of(true, None)));
        assert_eq!(stale, of(true, None));
        let taken = written(of(false, None), Some(of(true, None)), Some(of(true, None)));
        assert_eq!(taken, of(false, None));
        let stale = written(file(0o600), Some(of(false, None)), Some(file(0o755)));
        assert_eq!(stale, file(0o700));
    }

    #[test]
    fn both_changed_by_policy() {
        use ConflictPolicy::{Latest, Manual};
        let d = |policy, path, edited, old| {
            decide_put(
                policy,
                &put(path, Some("v1"), edited),
                Some(file("v2", "old", old)),
            )
        };
        assert_eq!(
            d(Manual, "a", Some(9), Some(1)),
            PutDecision::KeepAsConflict
        );
        assert_eq!(
            d(Manual, ".obsidian/app.json", None, None),
            PutDecision::Write
        );
        for policy in [Manual, ConflictPolicy::Unknown] {
            assert_eq!(
                decide_put(
                    policy,
                    &put(".obsidian/app.json", None, None),
                    Some(file("v2", "old", None))
                ),
                PutDecision::KeepInHistory
            );
        }
        assert_eq!(d(Latest, "a", Some(9), Some(1)), PutDecision::Write);
        assert_eq!(d(Latest, "a", Some(1), Some(9)), PutDecision::KeepInHistory);
        assert_eq!(
            d(Latest, ".obsidian/app.json", Some(1), Some(9)),
            PutDecision::KeepInHistory
        );
        assert_eq!(d(Latest, "a", None, Some(9)), PutDecision::Write);
        assert_eq!(d(Latest, "a", Some(1), None), PutDecision::Write);
    }

    #[test]
    fn a_deletion_never_removes_a_change() {
        let current = Some(file("v2", "x", None));
        assert_eq!(decide_delete("v1", current, false), DeleteDecision::Stale);
        assert_eq!(decide_delete("v2", current, false), DeleteDecision::Delete);
        assert_eq!(decide_delete("v1", None, false), DeleteDecision::Unchanged);
        let dir = Some(Current::Dir { version: "d" });
        assert_eq!(decide_delete("d", dir, true), DeleteDecision::Stale);
        assert_eq!(decide_delete("d", dir, false), DeleteDecision::Delete);
    }

    #[test]
    fn only_an_emptied_folder_waits() {
        assert!(empties(1, 0, 1));
        assert!(empties(500, 0, 500));
        assert!(!empties(500, 0, 499));
        // moved, not gone
        assert!(!empties(2, 2, 2));
        assert!(!empties(0, 0, 0));
    }

    #[test]
    fn moves_pair_one_to_one() {
        let empty = crate::hash::EMPTY_HASH;
        assert_eq!(
            moves(["a", "a", "b", empty], ["c", "a", empty]),
            [Some(1), None, None, None]
        );
    }

    #[test]
    fn edit_times_which_cannot_be_right_are_not_used() {
        assert_eq!(edit_age(9_000, Some(1_000), 10_000, 12_000), Some(3_000));
        assert_eq!(edit_age(9_000, None, 10_000, 12_000), Some(3_000));
        // later than when it was seen
        assert_eq!(edit_age(100_000, None, 10_000, 12_000), None);
        // older than the last time both sides were the same
        assert_eq!(edit_age(9_000, Some(50_000), 60_000, 60_000), None);
    }
}
