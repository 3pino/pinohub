//! What must hold, scenario by scenario. The numbers are those of the plan's table of the ways to
//! lose data.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pinohub_sync_protocol::api::{Choice, CommitRequest, NewContent, Op, OpResult, UpdateFolder};
use pinohub_sync_protocol::hash;
use pinohub_sync_protocol::path::MARKER_DIR;
use pinohub_sync_protocol::{ConflictPolicy, FolderSettings};
use serde::{Deserialize, Serialize};

pub use super::random::random_operations;
use super::{converge, Device, Rig, TestServer, Wrapped, CHILD_ENV};
use crate::{
    preview, Direction, Engine, EngineError, MassChange, ProblemKind, Runner, Status, Step,
    SyncReport, Triggers,
};

type Server = Arc<dyn TestServer>;

pub(crate) const STOPPED: &str = "stopped-at-step";

#[derive(Serialize, Deserialize)]
pub(crate) struct ChildTask {
    pub url: String,
    pub device: String,
    pub folder: String,
    pub root: PathBuf,
    pub state_db: PathBuf,
    pub step: usize,
}

fn latest() -> FolderSettings {
    FolderSettings {
        conflict: ConflictPolicy::Latest,
        ..FolderSettings::default()
    }
}

fn pair(rig: &Rig) -> (Device, Device) {
    (rig.device("a"), rig.device("b"))
}

fn needs_confirm(report: &SyncReport) -> MassChange {
    match &report.status {
        Status::NeedsConfirm(change) => change.clone(),
        other => panic!("expected a confirmation, got {other:?}: {report:?}"),
    }
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(p, c)| ((*p).to_owned(), (*c).to_owned()))
        .collect()
}

/// Whether a content is on one of the devices or anywhere on the server.
fn kept(content: &str, rig: &Rig, devices: &[&Device]) -> bool {
    devices
        .iter()
        .any(|d| d.files().values().any(|c| c == content))
        || rig.server_has(content)
}

fn numbered(device: &Device, count: usize, text: &str) {
    for i in 0..count {
        device.write(&format!("f{i:03}.md"), &format!("{text} {i}"));
    }
}

/// 1: a large part is deleted: nothing else changes, and "undo" brings it all back.
pub fn half_deleted_stops_and_can_be_undone(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 100, "content");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.files().len(), 100);
    for i in 0..50 {
        a.remove(&format!("f{i:03}.md"));
    }
    let change = needs_confirm(&a.sync());
    assert_eq!(change.direction, Direction::Outgoing);
    assert_eq!((change.counts.deleted, change.counts.total), (50, 100));
    assert_eq!(rig.share().len(), 100);
    b.sync_ok();
    assert_eq!(b.files().len(), 100);
    needs_confirm(&a.sync()); // it stays stopped
    let report = a.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate);
    assert_eq!(a.files(), b.files());
    assert_eq!(rig.share().len(), 100);

    // Everything overwritten: undo brings the old contents back and keeps the new in the history.
    let before = a.files();
    numbered(&a, 100, "encrypted");
    let change = needs_confirm(&a.sync());
    assert_eq!(change.counts.changed, 100);
    let report = a.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate, "{report:?}");
    assert_eq!(a.files(), before);
    assert_eq!(rig.share(), before);
    assert!(rig.server_has("encrypted 0"));
}

/// 1: "apply" sends the deletions, and the other device asks in turn.
pub fn half_deleted_can_be_applied(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 100, "content");
    a.sync_ok();
    b.sync_ok();
    for i in 0..50 {
        a.remove(&format!("f{i:03}.md"));
    }
    let change = needs_confirm(&a.sync());
    a.engine().approve(&change.token).expect("approve");
    assert_eq!(a.sync_ok().deleted_remote, 50);
    assert_eq!(rig.share().len(), 50);
    let change = needs_confirm(&b.sync());
    assert_eq!(change.direction, Direction::Incoming);
    assert_eq!(b.files().len(), 100);
    b.engine().approve(&change.token).expect("approve");
    assert_eq!(b.sync_ok().deleted_local, 50);
    converge(&rig, &mut [&mut a, &mut b]);
}

/// 1: a device can refuse what the others did: its own files become current again.
pub fn incoming_deletions_can_be_refused(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 80, "content");
    a.sync_ok();
    b.sync_ok();
    let before = b.files();
    for i in 0..40 {
        a.remove(&format!("f{i:03}.md"));
    }
    for i in 40..80 {
        a.write(&format!("f{i:03}.md"), &format!("overwritten {i}"));
    }
    let change = needs_confirm(&a.sync());
    a.engine().approve(&change.token).expect("approve");
    a.sync_ok();
    let change = needs_confirm(&b.sync());
    assert_eq!((change.counts.deleted, change.counts.changed), (40, 40));
    let report = b.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate, "{report:?}");
    assert_eq!(b.files(), before);
    assert_eq!(rig.share(), before);
    assert!(rig.server_has("overwritten 40"));
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.files(), before);
}

/// 2: the folder is renamed, replaced or emptied.
pub fn folder_gone_or_emptied_stops(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("one.md", "1");
    a.write("two/three.md", "3");
    a.sync_ok();
    b.sync_ok();
    let both = a.files();
    let elsewhere = rig.scratch("elsewhere");

    fs::rename(&a.root, elsewhere.join("a")).expect("move away");
    assert_eq!(a.sync().status, Status::FolderMissing);
    assert!(!a.root.exists());
    assert_eq!(rig.share(), both);
    fs::rename(elsewhere.join("a"), &a.root).expect("move back");
    a.sync_ok();

    // emptied: a confirmation, however few the files
    a.remove("one.md");
    a.remove("two");
    let change = needs_confirm(&a.sync());
    assert_eq!(change.counts.deleted, 2);
    assert_eq!(rig.share(), both);
    b.sync_ok();
    assert_eq!(b.files(), both);
    let report = a.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate, "{report:?}");
    assert_eq!(a.files(), both);

    // an empty folder in its place: the marker is not made again
    fs::rename(&a.root, elsewhere.join("old")).expect("move away");
    fs::create_dir(&a.root).expect("empty folder");
    assert_eq!(a.sync().status, Status::FolderMissing);
    assert!(!a.root.join(MARKER_DIR).exists());
    assert_eq!(rig.share(), both);
}

/// 3: the server's storage is away, or the folder is no longer registered.
pub fn storage_gone_stops(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("x.md", "x");
    a.sync_ok();
    b.sync_ok();
    rig.server.set_storage(false);
    a.write("y.md", "y");
    a.remove("x.md");
    assert!(matches!(a.sync().status, Status::Offline(_)));
    assert!(matches!(b.sync().status, Status::Offline(_)));
    rig.server.set_storage(true);
    assert_eq!(rig.share(), map(&[("x.md", "x")]));
    assert_eq!(b.files(), map(&[("x.md", "x")]));

    rig.remote().delete_folder(&rig.folder).expect("unregister");
    assert_eq!(a.sync().status, Status::RemoteFolderMissing);
    assert_eq!(b.sync().status, Status::RemoteFolderMissing);
    assert_eq!(a.files(), map(&[("y.md", "y")]));
    assert_eq!(b.files(), map(&[("x.md", "x")]));
}

/// 4: two devices edit one file while apart: both contents can be had, and no file is added.
pub fn offline_edits_keep_both(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("note.md", "base");
    a.sync_ok();
    b.sync_ok();
    a.write("note.md", "from a");
    b.write("note.md", "from b");
    a.sync_ok();
    let report = b.sync_ok();
    assert_eq!(report.new_conflicts, 1);
    assert_eq!(report.conflicts, 0, "counted before the commit");
    assert_eq!(b.files(), map(&[("note.md", "from a")]));
    let conflicts = rig.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].path, "note.md");
    assert_eq!(conflicts[0].content.hash, hash::hash_bytes(b"from b"));
    assert_eq!(a.sync_ok().conflicts, 1);
    // a later edit is an ordinary change; the conflict waits
    a.write("note.md", "a again");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.files(), map(&[("note.md", "a again")]));
    assert_eq!(rig.conflicts().len(), 1);
}

/// 4: with `latest`, the one edited later is current, and the other is in the history.
pub fn offline_edits_latest_wins(server: Server) {
    let rig = Rig::with(server, latest());
    let (mut a, mut b) = pair(&rig);
    a.write("note.md", "base");
    a.sync_ok();
    b.sync_ok();
    let later = || thread::sleep(Duration::from_millis(300));

    // the later edit arrives first
    a.write("note.md", "a older");
    later();
    b.write("note.md", "b newer");
    b.sync_ok();
    let report = a.sync_ok();
    assert_eq!(report.new_conflicts, 0);
    assert_eq!(a.files(), map(&[("note.md", "b newer")]));
    assert!(rig.server_has("a older"));

    // the later edit arrives second
    a.write("note.md", "a first");
    later();
    b.write("note.md", "b second");
    a.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert_eq!(a.files(), map(&[("note.md", "b second")]));
    assert_eq!(rig.share(), map(&[("note.md", "b second")]));
    assert!(rig.server_has("a first"));
    assert!(rig.conflicts().is_empty());

    // a change wins over a deletion, whichever comes first
    a.remove("note.md");
    later();
    b.write("note.md", "edited, not deleted");
    a.write("other.md", "keeps the folder from being empty");
    a.sync_ok();
    b.sync_ok();
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(
        a.files().get("note.md").map(String::as_str),
        Some("edited, not deleted")
    );
}

/// Runs `action` the first time the engine passes a step which `matches`.
fn once(
    matches: impl Fn(&Step<'_>) -> bool + Send + Sync + 'static,
    action: impl Fn() + Send + Sync + 'static,
) -> impl Fn(Step<'_>) + Send + Sync + 'static {
    let done = AtomicBool::new(false);
    move |step: Step<'_>| {
        if matches(&step) && !done.swap(true, Ordering::SeqCst) {
            action();
        }
    }
}

fn writes(path: PathBuf, content: &'static str) -> impl Fn() + Send + Sync + 'static {
    move || fs::write(&path, content).expect("write during the cycle")
}

/// 5: the file changes between the comparison and the change of the local file.
pub fn edits_during_a_cycle_are_kept(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("note.md", "base");
    a.write("gone.md", "to be deleted");
    a.sync_ok();
    b.sync_ok();
    b.write("note.md", "from b");
    b.remove("gone.md");
    b.write("new.md", "new from b");
    b.sync_ok();

    let replacing = once(
        |s| matches!(s, Step::Replacing("note.md")),
        writes(a.path("note.md"), "typed meanwhile"),
    );
    let removing = once(
        |s| matches!(s, Step::Removing("gone.md")),
        writes(a.path("gone.md"), "kept meanwhile"),
    );
    let creating = once(
        |s| matches!(s, Step::Downloaded("new.md")),
        writes(a.path("new.md"), "made meanwhile"),
    );
    a.observe(move |step| {
        replacing(step);
        removing(step);
        creating(step);
    });
    assert_eq!(a.sync().status, Status::Syncing);
    assert_eq!(a.read("note.md").as_deref(), Some("typed meanwhile"));
    assert_eq!(a.read("gone.md").as_deref(), Some("kept meanwhile"));
    assert_eq!(a.read("new.md").as_deref(), Some("made meanwhile"));
    converge(&rig, &mut [&mut a, &mut b]);
    for content in [
        "typed meanwhile",
        "kept meanwhile",
        "made meanwhile",
        "from b",
        "new from b",
    ] {
        assert!(kept(content, &rig, &[&a, &b]), "{content}");
    }

    // right after the reading
    b.write("note.md", "b again");
    b.sync_ok();
    a.observe(once(
        |s| matches!(s, Step::Scanned),
        writes(a.path("note.md"), "typed after the reading"),
    ));
    a.sync();
    assert_eq!(
        a.read("note.md").as_deref(),
        Some("typed after the reading")
    );
    converge(&rig, &mut [&mut a, &mut b]);
    assert!(kept("typed after the reading", &rig, &[&a, &b]));
    assert!(kept("b again", &rig, &[&a, &b]));
}

/// A state with every kind of change waiting on device `a`.
fn busy(rig: &Rig) -> (Device, Device) {
    let (mut a, mut b) = pair(rig);
    for (path, content) in [
        ("keep.md", "keep"),
        ("edit_here.md", "v0 here"),
        ("delete_here.md", "delete here"),
        ("edit_there.md", "v0 there"),
        ("delete_there.md", "delete there"),
        ("both.md", "v0 both"),
        ("folder_gone/x.md", "x"),
        ("kind", "was a file"),
        ("moved/m.md", "moved content"),
    ] {
        a.write(path, content);
    }
    a.sync_ok();
    b.sync_ok();
    b.write("edit_there.md", "v1 there");
    b.remove("delete_there.md");
    b.write("both.md", "from b");
    b.write("new_there.md", "new there");
    b.remove("folder_gone");
    b.remove("kind");
    b.write("kind/inside.md", "inside");
    b.write("folder_new_there/n.md", "n");
    b.write("fresh/child.md", "a folder there");
    b.sync_ok();
    a.write("edit_here.md", "v1 here");
    a.remove("delete_here.md");
    a.write("both.md", "from a");
    a.write("new_here.md", "new here");
    a.rename("moved/m.md", "moved_to/m.md");
    a.write("folder_new_here/h.md", "h");
    a.write("fresh", "a file here");
    (a, b)
}

/// After any interruption, the devices must come to this.
fn check_busy(rig: &Rig, a: &Device, b: &Device) {
    let files = a.files();
    assert_eq!(files, b.files());
    let mut expected = map(&[
        ("keep.md", "keep"),
        ("edit_here.md", "v1 here"),
        ("edit_there.md", "v1 there"),
        ("both.md", "from b"),
        ("new_there.md", "new there"),
        ("kind/inside.md", "inside"),
        ("folder_new_there/n.md", "n"),
        ("fresh/child.md", "a folder there"),
        ("new_here.md", "new here"),
        ("moved_to/m.md", "moved content"),
        ("folder_new_here/h.md", "h"),
    ]);
    // the file which made room for the folder of the same name
    let copy = files
        .keys()
        .find(|p| p.starts_with("fresh (a "))
        .expect("the renamed file")
        .clone();
    expected.insert(copy, "a file here".into());
    assert_eq!(files, expected);
    for content in [
        "from a",
        "delete here",
        "delete there",
        "v0 both",
        "v0 here",
        "v0 there",
        "x",
        "was a file",
    ] {
        assert!(rig.server_has(content), "{content}");
    }
}

/// 6: the engine stops at each step in turn; the next run completes without loss.
pub fn stopped_at_every_step(server: Server) {
    for stop_at in 1.. {
        let rig = Rig::new(server.clone());
        let (mut a, mut b) = busy(&rig);
        let count = AtomicUsize::new(0);
        a.observe(move |_| {
            if count.fetch_add(1, Ordering::SeqCst) + 1 == stop_at {
                // unwinds without the panic message
                resume_unwind(Box::new(STOPPED));
            }
        });
        let stopped = match catch_unwind(AssertUnwindSafe(|| a.sync())) {
            Ok(_) => false,
            Err(payload) if payload.downcast_ref() == Some(&STOPPED) => true,
            // a real failure
            Err(payload) => resume_unwind(payload),
        };
        a.reopen();
        converge(&rig, &mut [&mut a, &mut b]);
        check_busy(&rig, &a, &b);
        if !stopped {
            assert!(stop_at > 30, "only {stop_at} steps were passed");
            return;
        }
    }
}

/// 6: the same with the process ending at each step, without any clean-up. Needs the server over
/// HTTP; `child` is the name of the test which runs [`super::crash_child`].
pub fn killed_at_every_step(server: Server, child: &str) {
    let Some(url) = server.url() else {
        return;
    };
    for stop_at in 1.. {
        let rig = Rig::new(server.clone());
        let (mut a, mut b) = busy(&rig);
        drop(a.take_engine());
        let task = ChildTask {
            url: url.clone(),
            device: a.name.clone(),
            folder: a.folder.clone(),
            root: a.root.clone(),
            state_db: a.state_db.clone(),
            step: stop_at,
        };
        let output = std::process::Command::new(std::env::current_exe().expect("this program"))
            .args(["--exact", child, "--nocapture", "--test-threads=1"])
            .env(CHILD_ENV, serde_json::to_string(&task).expect("task"))
            .output()
            .expect("run the child");
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        let stopped = !output.status.success();
        assert!(
            !stopped || said.contains(STOPPED),
            "the child failed: {said}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(said.contains("running 1 test"), "no child test: {said}");
        a.reopen();
        converge(&rig, &mut [&mut a, &mut b]);
        check_busy(&rig, &a, &b);
        if !stopped {
            assert!(stop_at > 30, "only {stop_at} steps were passed");
            return;
        }
    }
}

/// 7: the device's state is lost: both sides are joined, and nothing is deleted.
pub fn lost_state_deletes_nothing(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 5, "content");
    a.sync_ok();
    b.sync_ok();
    a.remove("f001.md");
    a.write("f002.md", "changed");
    a.lose_state();
    let report = a.sync_ok();
    assert_eq!((report.deleted_local, report.deleted_remote), (0, 0));
    assert_eq!(a.read("f001.md").as_deref(), Some("content 1"));
    assert_eq!(rig.share().len(), 5);
    assert!(rig.server_has("changed"));
    b.sync_ok();
    assert_eq!(b.files().len(), 5);
    converge(&rig, &mut [&mut a, &mut b]);
}

/// 8: the server's database goes back to an older copy.
pub fn server_rollback_deletes_nothing(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("old.md", "old v0");
    a.write("deleted_later.md", "deleted later");
    a.sync_ok();
    b.sync_ok();
    let snapshot = rig.server.snapshot();
    a.write("after.md", "after");
    a.write("old.md", "old v2");
    a.remove("deleted_later.md");
    a.sync_ok();
    b.sync_ok();
    rig.server.restore(snapshot);
    for device in [&mut a, &mut b] {
        let report = device.sync_ok();
        assert_eq!((report.deleted_local, report.deleted_remote), (0, 0));
        assert_eq!(device.read("after.md").as_deref(), Some("after"));
    }
    converge(&rig, &mut [&mut a, &mut b]);
    assert!(a.exists("deleted_later.md"), "a deletion the server forgot");
    for content in ["old v0", "old v2", "after"] {
        assert!(kept(content, &rig, &[&a, &b]), "{content}");
    }
}

fn has_problem(report: &SyncReport, path: &str, kind: &ProblemKind) -> bool {
    report
        .problems
        .iter()
        .any(|p| p.path == path && p.kind == *kind)
}

/// 9: names which differ only by case, or cannot be used everywhere, are listed and never deleted.
pub fn unusable_names_are_listed(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("note.md", "n");
    a.sync_ok();
    b.sync_ok();
    // a rename of the case only is a rename
    a.rename("note.md", "Note.md");
    assert!(a.sync_ok().problems.is_empty());
    assert_eq!(rig.share(), map(&[("Note.md", "n")]));
    b.sync_ok();
    assert_eq!(b.files(), map(&[("Note.md", "n")]));

    // two devices make names differing by case
    a.write("Photo.md", "a photo");
    b.write("photo.md", "b photo");
    a.sync_ok();
    let report = b.sync_ok();
    assert!(has_problem(&report, "photo.md", &ProblemKind::NameClash));
    assert_eq!(
        b.files().get("photo.md").map(String::as_str),
        Some("b photo")
    );
    assert_eq!(
        rig.share(),
        map(&[("Note.md", "n"), ("Photo.md", "a photo")])
    );

    #[cfg(unix)]
    {
        a.write("note.md", "other");
        a.write("bad:name.md", "colon");
        a.write("what?.md", "question");
        a.write("ends./x.md", "period");
        let report = a.sync_ok();
        assert!(has_problem(&report, "note.md", &ProblemKind::NameClash));
        for path in ["bad:name.md", "what?.md", "ends."] {
            assert!(
                has_problem(&report, path, &ProblemKind::InvalidName),
                "{path}"
            );
        }
        assert_eq!(a.files().len(), 6);
        assert_eq!(rig.share().len(), 2);
        a.remove("note.md");
        a.remove("bad:name.md");
        assert_eq!(a.sync_ok().deleted_remote, 0);
        assert_eq!(rig.share().len(), 2);
    }
}

/// 10: a folder with other contents is added: both sides are joined, and differing files conflict.
pub fn first_sync_of_different_folders(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.write("x.md", "a-x");
    a.write("only_a.md", "a");
    a.sync_ok();
    let mut b = rig.device("b");
    b.write("x.md", "b-x");
    b.write("only_b.md", "b");
    let counts = preview(&b.config(), b.remote.as_ref()).expect("preview");
    assert_eq!(
        (counts.local_files, counts.remote_files, counts.different),
        (2, 2, 1)
    );
    assert_eq!((counts.local_bytes, counts.remote_bytes), (4, 4));
    let report = b.sync_ok();
    assert_eq!(report.new_conflicts, 1);
    assert_eq!((report.deleted_local, report.deleted_remote), (0, 0));
    let joined = map(&[("x.md", "a-x"), ("only_a.md", "a"), ("only_b.md", "b")]);
    assert_eq!(b.files(), joined);
    assert!(rig.server_has("b-x"));
    a.sync_ok();
    assert_eq!(a.files(), joined);
}

/// 11: no space: refused before writing, and the file there is not replaced.
pub fn no_space(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("x.md", "old");
    a.sync_ok();
    b.sync_ok();
    a.write("x.md", "new content");
    a.write("y.md", "y");
    a.sync_ok();
    let old = map(&[("x.md", "old")]);

    b.reserve_bytes = u64::MAX / 2;
    b.reopen();
    assert_eq!(b.sync().status, Status::DiskFull);
    assert_eq!(b.files(), old);
    b.reserve_bytes = 0;

    // a download which breaks off
    let mut broken = Wrapped::new(b.remote.clone());
    broken.break_downloads = true;
    let working = std::mem::replace(&mut b.remote, Arc::new(broken));
    b.reopen();
    assert!(matches!(b.sync().status, Status::Offline(_)));
    assert_eq!(b.files(), old);
    b.remote = working;
    b.reopen();

    // writing fails: a file where the folder for temporary files belongs
    let tmp = b.root.join(MARKER_DIR).join("tmp");
    let _ = fs::remove_dir_all(&tmp);
    fs::write(&tmp, "in the way").expect("block");
    let report = b.sync();
    assert_eq!(report.status, Status::Syncing);
    assert!(!report.problems.is_empty());
    assert_eq!(b.files(), old);
    fs::remove_file(&tmp).expect("unblock");

    b.sync_ok();
    assert_eq!(b.files(), a.files());
    let left = fs::read_dir(&tmp).map(Iterator::count).unwrap_or(0);
    assert_eq!(left, 0, "temporary files remain");
}

/// 13: a file being written is not sent before it is still.
pub fn file_being_written(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.quiet = Duration::from_secs(3600);
    a.reopen();
    a.write("big.md", "half");
    let report = a.sync();
    assert_eq!((report.status, report.pending), (Status::Syncing, 1));
    assert!(rig.share().is_empty());
    a.set_modified("big.md", SystemTime::now() - Duration::from_secs(7200));
    a.sync_ok();
    assert_eq!(rig.share(), map(&[("big.md", "half")]));

    // it changes while it is sent
    a.quiet = Duration::ZERO;
    a.reopen();
    a.write("doc.md", "first");
    a.observe(once(
        |s| matches!(s, Step::Uploading("doc.md")),
        writes(a.path("doc.md"), "SECOND VERSION"),
    ));
    assert_eq!(a.sync().status, Status::Syncing);
    assert!(!rig.share().contains_key("doc.md"));
    a.sync_ok();
    assert_eq!(
        rig.share().get("doc.md").map(String::as_str),
        Some("SECOND VERSION")
    );
}

/// 14: a write to the share itself keeps what was there before.
pub fn share_overwrite_keeps_the_previous(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("doc.md", "v1");
    a.write("stays.md", "stays");
    a.sync_ok();
    b.sync_ok();
    rig.server
        .share_write(&rig.folder, "doc.md", b"v2 over smb");
    a.sync_ok();
    assert_eq!(a.read("doc.md").as_deref(), Some("v2 over smb"));
    assert!(rig.server_has("v1"));

    // a device which edited meanwhile loses nothing either
    b.write("doc.md", "b edit");
    assert_eq!(b.sync_ok().new_conflicts, 1);
    assert_eq!(b.read("doc.md").as_deref(), Some("v2 over smb"));
    assert!(rig.server_has("b edit"));

    rig.server.share_delete(&rig.folder, "doc.md");
    a.sync_ok();
    assert!(!a.exists("doc.md"));
    assert!(rig.server_has("v2 over smb"));
}

/// 16: wrong times of files change nothing but the choice of `latest`, which then takes the one
/// which arrives later.
pub fn clocks_do_not_matter(server: Server) {
    let rig = Rig::new(server.clone());
    let (mut a, mut b) = pair(&rig);
    let past = UNIX_EPOCH + Duration::from_secs(946_684_800); // 2000
    let future = UNIX_EPOCH + Duration::from_secs(4_102_444_800); // 2100
    a.write("t.md", "past");
    a.set_modified("t.md", past);
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.read("t.md").as_deref(), Some("past"));
    let copied = fs::metadata(b.path("t.md"))
        .and_then(|m| m.modified())
        .expect("time");
    let off = copied.duration_since(past).unwrap_or_default();
    assert!(off < Duration::from_secs(2), "{copied:?}");
    a.write("t.md", "future");
    a.set_modified("t.md", future);
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.read("t.md").as_deref(), Some("future"));
    a.set_modified("t.md", SystemTime::now());
    assert!(!a.sync_ok().changed(), "a time alone is not a change");

    let rig = Rig::with(server, latest());
    let (mut c, mut d) = pair(&rig);
    c.write("n.md", "base");
    c.sync_ok();
    d.sync_ok();
    c.write("n.md", "c from the future");
    c.set_modified("n.md", future);
    d.write("n.md", "d now");
    c.sync_ok();
    d.sync_ok();
    assert_eq!(rig.share(), map(&[("n.md", "d now")]));
    c.sync_ok();
    c.write("n.md", "c again from the future");
    c.set_modified("n.md", future);
    d.write("n.md", "d again");
    d.sync_ok();
    c.sync_ok();
    assert_eq!(rig.share(), map(&[("n.md", "c again from the future")]));
    assert!(rig.server_has("d again"));
}

fn link_to_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("link");
    #[cfg(windows)]
    if std::os::windows::fs::symlink_dir(target, link).is_err() {
        // a junction needs no privilege
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .expect("mklink");
        assert!(status.success(), "cannot make a junction");
    }
}

/// 19: links are not followed, neither to read nor to write nor to delete.
pub fn links_are_not_followed(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("dir/f.md", "f");
    a.sync_ok();
    b.sync_ok();
    let outside = rig.scratch("outside");
    fs::write(outside.join("secret.md"), "secret").expect("write");
    link_to_dir(&outside, &a.path("link"));
    // a synchronised folder becomes a link to one with a file of the same content
    let replaced = rig.scratch("replaced");
    fs::write(replaced.join("f.md"), "f").expect("write");
    a.remove("dir");
    link_to_dir(&replaced, &a.path("dir"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("secret.md"), a.path("file_link.md")).expect("link");

    let report = a.sync_ok();
    assert!(has_problem(&report, "link", &ProblemKind::Link));
    assert!(has_problem(&report, "dir", &ProblemKind::Link));
    assert_eq!(rig.share(), map(&[("dir/f.md", "f")]));

    b.write("link/planted.md", "planted");
    b.write("file_link.md", "over the link");
    b.remove("dir/f.md");
    b.sync_ok();
    a.sync_ok();
    assert_eq!(
        fs::read_to_string(outside.join("secret.md")).unwrap(),
        "secret"
    );
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(replaced.join("f.md")).unwrap(), "f");
    assert_eq!(fs::read_dir(&replaced).unwrap().count(), 1);
}

/// 20: paths which leave the folder are refused by the device and by the server.
pub fn bad_paths_are_refused(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.write("ok.md", "ok");
    a.sync_ok();
    let entry = rig.entries().remove("ok.md").expect("entry");
    let mut tampered = Wrapped::new(a.remote.clone());
    for path in [
        "../evil.md",
        "/tmp/pinohub-sync-evil.md",
        "C:/evil.md",
        "a/../../evil.md",
        "x\\..\\..\\evil.md",
        ".pino-sync/folder.json",
    ] {
        let mut bad = entry.clone();
        bad.path = path.into();
        bad.version = "bad".into();
        tampered.extra_entries.push(bad);
    }
    let mut bad = entry.clone();
    bad.path = "bad-hash.md".into();
    if let Some(content) = &mut bad.content {
        content.hash = "../../evil".into();
    }
    tampered.extra_entries.push(bad);
    let working = std::mem::replace(&mut a.remote, Arc::new(tampered));
    a.reopen();
    let report = a.sync_ok();
    let refused = report
        .problems
        .iter()
        .filter(|p| p.kind == ProblemKind::BadServerEntry)
        .count();
    assert_eq!(refused, 6, "{:?}", report.problems);
    let above = a.root.parent().expect("parent");
    assert!(!above.join("evil.md").exists());
    assert!(!Path::new("/tmp/pinohub-sync-evil.md").exists());
    assert_eq!(a.files(), map(&[("ok.md", "ok")]));
    a.remote = working;
    a.reopen();
    a.sync_ok();

    let content = NewContent {
        hash: hash::hash_bytes(b"ok"),
        size: 2,
        executable: false,
        modified_ms: 0,
        edit_age_ms: None,
    };
    let request = CommitRequest {
        device: "a".into(),
        ops: vec![
            Op::Put {
                path: "../evil.md".into(),
                content,
                base: None,
            },
            Op::Mkdir {
                path: "a/..".into(),
            },
            Op::Delete {
                path: "C:".into(),
                base: entry.version,
            },
        ],
        allow_mass_change: false,
    };
    let response = rig.remote().commit(&rig.folder, &request).expect("commit");
    assert!(
        response
            .results
            .iter()
            .all(|r| matches!(r, OpResult::Rejected { .. })),
        "{:?}",
        response.results
    );
}

/// A renamed folder is not sent again, is not a large deletion, and is copied locally elsewhere.
pub fn renames_are_not_resent(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    for i in 0..220 {
        a.write(&format!("old/f{i:03}.md"), &format!("note {i}"));
    }
    a.sync_ok();
    b.sync_ok();
    let counted_a = Arc::new(Wrapped::new(a.remote.clone()));
    let counted_b = Arc::new(Wrapped::new(b.remote.clone()));
    a.remote = counted_a.clone();
    b.remote = counted_b.clone();
    a.reopen();
    b.reopen();
    a.rename("old", "new");
    let report = a.sync_ok();
    assert_eq!(report.deleted_remote, 220);
    assert_eq!(counted_a.uploads.load(Ordering::SeqCst), 0);
    b.sync_ok();
    assert_eq!(counted_b.downloads.load(Ordering::SeqCst), 0);
    assert!(!b.exists("old"));
    assert_eq!(a.files(), b.files());
}

/// A file becomes a folder of the same name and the other way round, also on both sides at once.
pub fn files_and_folders_swap(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("one", "a file");
    a.write("two/x.md", "x");
    a.sync_ok();
    b.sync_ok();
    a.remove("one");
    a.write("one/y.md", "now a folder");
    a.remove("two");
    a.write("two", "now a file");
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(
        b.files(),
        map(&[("one/y.md", "now a folder"), ("two", "now a file")])
    );

    a.write("three", "a's file");
    b.write("three/z.md", "b's folder");
    a.sync_ok();
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.read("three").as_deref(), Some("a's file"));
    assert!(a.files().values().any(|c| c == "b's folder"));
    for content in ["a file", "x"] {
        assert!(rig.server_has(content), "{content}");
    }
}

/// Folders are synchronised; one holding excluded files stays when the others delete it.
pub fn folders_and_excluded_leftovers(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.mkdir("empty");
    a.write("d/f.md", "f");
    a.write("root.md", "root");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.dirs(), BTreeSet::from(["d".into(), "empty".into()]));
    b.write("d/.DS_Store", "junk");
    a.remove("empty");
    a.remove("d");
    a.sync_ok();
    b.sync_ok();
    assert!(!b.exists("empty"));
    assert!(b.exists("d/.DS_Store") && !b.exists("d/f.md"));
    b.sync_ok();
    a.sync_ok();
    assert!(a.dirs().is_empty(), "the kept folder is not sent back");

    b.write("d/g.md", "g");
    b.sync_ok();
    a.sync_ok();
    assert_eq!(a.read("d/g.md").as_deref(), Some("g"));
    assert!(!a.exists("d/.DS_Store"));

    a.remove("d");
    a.sync_ok();
    b.sync_ok();
    assert!(b.exists("d/.DS_Store"));
    b.remove("d/.DS_Store");
    b.sync_ok();
    assert!(!b.exists("d"));
    converge(&rig, &mut [&mut a, &mut b]);
}

/// The choices of a conflict; none of them loses a content.
pub fn conflicts_can_be_resolved(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("n.md", "base");
    a.sync_ok();
    b.sync_ok();
    let conflict = |a: &mut Device, b: &mut Device, ours: &str, theirs: &str| {
        a.write("n.md", ours);
        b.write("n.md", theirs);
        a.sync_ok();
        b.sync_ok();
        let mut open = rig.conflicts();
        assert_eq!(open.len(), 1);
        open.remove(0)
    };

    let found = conflict(&mut a, &mut b, "a1", "b1");
    let shown = found.current.map(|e| e.version);
    a.write("n.md", "a2");
    a.sync_ok();
    let stale = b
        .engine()
        .resolve_conflict(&found.id, Choice::Conflict, shown);
    assert!(matches!(stale, Err(EngineError::Remote(_))), "{stale:?}");
    let current = rig.conflicts()[0]
        .current
        .as_ref()
        .map(|e| e.version.clone());
    b.engine()
        .resolve_conflict(&found.id, Choice::Conflict, current)
        .expect("choose the other");
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.files(), map(&[("n.md", "b1")]));
    assert!(rig.conflicts().is_empty());
    assert!(rig.server_has("a2"));

    let found = conflict(&mut a, &mut b, "a3", "b3");
    let current = found.current.map(|e| e.version);
    a.engine()
        .resolve_conflict(&found.id, Choice::Both, current)
        .expect("keep both");
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.files(), map(&[("n.md", "a3"), ("n (b kept).md", "b3")]));

    let found = conflict(&mut a, &mut b, "a4", "b4");
    let current = found.current.map(|e| e.version);
    a.engine()
        .resolve_conflict(&found.id, Choice::Current, current)
        .expect("keep the current one");
    assert!(rig.conflicts().is_empty());
    assert!(rig.server_has("b4"));
}

/// `.obsidian` does not conflict: the later one is current, the other in the history.
pub fn obsidian_settings_do_not_conflict(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write(".obsidian/app.json", "{0}");
    a.sync_ok();
    b.sync_ok();
    a.write(".obsidian/app.json", "{a}");
    b.write(".obsidian/app.json", "{b}");
    a.sync_ok();
    assert_eq!(b.sync_ok().new_conflicts, 0);
    a.sync_ok();
    assert_eq!(a.read(".obsidian/app.json").as_deref(), Some("{b}"));
    assert!(rig.server_has("{a}"));
    a.write(".obsidian/workspace.json", "window positions");
    assert!(!a.sync_ok().changed());
}

/// 21: excluding a path deletes it nowhere.
pub fn excluding_does_not_delete(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("private/p.md", "p");
    a.write("x.md", "x");
    a.sync_ok();
    b.sync_ok();
    let exclude = |patterns: &[&str]| {
        let settings = FolderSettings {
            excludes: patterns.iter().map(|p| (*p).to_owned()).collect(),
            ..FolderSettings::default()
        };
        rig.remote()
            .update_folder(&rig.folder, &UpdateFolder { settings })
            .expect("settings");
    };
    exclude(&["private/"]);
    a.sync_ok();
    b.sync_ok();
    assert!(a.exists("private/p.md") && b.exists("private/p.md"));
    a.write("private/p.md", "changed here only");
    a.sync_ok();
    assert_eq!(
        rig.share().get("private/p.md").map(String::as_str),
        Some("p")
    );
    a.remove("private");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(
        rig.share().get("private/p.md").map(String::as_str),
        Some("p")
    );
    assert!(b.exists("private/p.md"));
    exclude(&[]);
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.read("private/p.md").as_deref(), Some("p"));
}

pub fn pause_and_preview(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.write("x.md", "x");
    a.engine().set_paused(true).expect("pause");
    assert_eq!(a.sync().status, Status::Paused);
    a.reopen();
    assert_eq!(a.sync().status, Status::Paused);
    assert!(rig.share().is_empty());
    a.engine().set_paused(false).expect("resume");
    a.sync_ok();

    // another folder cannot be added over this one
    let other = Engine::add(
        {
            let mut config = a.config();
            config.folder_id = "another".into();
            config.state_db = rig.scratch("state").join("another.db");
            config
        },
        a.remote.clone(),
    );
    assert!(matches!(other, Err(EngineError::Config(_))));

    // removing keeps the files, here and on the server
    a.take_engine().remove().expect("remove");
    assert!(a.exists("x.md"));
    assert!(!a.root.join(MARKER_DIR).join("folder.json").exists());
    assert!(!a.state_db.exists());
    assert_eq!(rig.share(), map(&[("x.md", "x")]));
}

/// An approval covers the change which was shown, not a larger one.
pub fn confirmation_covers_only_what_was_shown(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    numbered(&a, 40, "content");
    a.sync_ok();
    for i in 0..30 {
        a.remove(&format!("f{i:03}.md"));
    }
    let first = needs_confirm(&a.sync());
    assert!(matches!(
        a.engine().approve("another"),
        Err(EngineError::Stale)
    ));
    a.engine().approve(&first.token).expect("approve");
    for i in 30..35 {
        a.remove(&format!("f{i:03}.md"));
    }
    let second = needs_confirm(&a.sync());
    assert_ne!(first.token, second.token);
    assert_eq!(rig.share().len(), 40);
    a.engine().approve(&second.token).expect("approve");
    a.sync_ok();
    assert_eq!(rig.share().len(), 5);
}

/// The host chooses when to synchronise, and can change it while running.
pub fn runner_follows_its_triggers(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    let (send, reports) = mpsc::channel();
    let runner = Runner::start(a.take_engine(), Triggers::default(), move |report| {
        let _ = send.send(report.expect("sync"));
    });
    let wait = Duration::from_secs(30);
    let settled = |runner: &Runner| {
        let (done, is_done) = mpsc::channel();
        runner.run(move |_| {
            let _ = done.send(());
        });
        is_done.recv_timeout(wait).expect("the runner answers");
    };
    a.write("x.md", "x");
    assert!(reports.recv_timeout(Duration::from_millis(300)).is_err());
    runner.sync_now();
    assert_eq!(reports.recv_timeout(wait).expect("asked").uploaded, 1);

    runner.set_triggers(Triggers {
        interval: Some(Duration::from_millis(50)),
        watch: None,
    });
    reports.recv_timeout(wait).expect("first interval");
    reports.recv_timeout(wait).expect("second interval");

    runner.set_triggers(Triggers::default());
    settled(&runner);
    reports.try_iter().for_each(drop);
    assert!(reports.recv_timeout(Duration::from_millis(300)).is_err());

    runner.set_triggers(Triggers {
        interval: None,
        watch: Some(Duration::from_millis(100)),
    });
    settled(&runner);
    a.write("y.md", "y");
    loop {
        if reports
            .recv_timeout(wait)
            .expect("a change is noticed")
            .uploaded
            == 1
        {
            break;
        }
    }

    runner.run(|engine| engine.set_paused(true).expect("pause"));
    runner.sync_now();
    loop {
        if reports.recv_timeout(wait).expect("paused").status == Status::Paused {
            break;
        }
    }
    assert!(runner.stop().is_some());
}
