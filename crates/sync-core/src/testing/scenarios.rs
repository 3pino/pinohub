//! What must hold, scenario by scenario. The numbers are those of the plan's table of the ways to
//! lose data.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pinohub_sync_protocol::api::{
    Choice, CommitRequest, NewContent, Op, OpResult, ResolveRequest, RestoreRequest, RevertMode,
    RevertRequest, RevertResponse, UpdateFolder,
};
use pinohub_sync_protocol::exclude::Platform;
use pinohub_sync_protocol::hash;
use pinohub_sync_protocol::history::APPEND_SYNC_MS;
use pinohub_sync_protocol::path::MARKER_DIR;
use pinohub_sync_protocol::{
    Change, ChangeKind, ChangedFile, ConflictPolicy, DeviceStatus, Failure, FileAction, FolderInfo,
    FolderSettings, ShareSummary,
};
use serde::{Deserialize, Serialize};

pub use super::random::random_operations;
use super::{converge, Device, Rig, TestServer, Wrapped, CHILD_ENV};
use crate::{
    preview, Direction, Engine, EngineConfig, EngineError, Gate, Hold, JoinChoice, MassChange,
    ProblemKind, Remote, Runner, Status, Step, SyncReport, Triggers,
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

fn replace_remote(device: &mut Device, remote: Wrapped) -> Arc<dyn Remote> {
    let working = std::mem::replace(&mut device.remote, Arc::new(remote));
    device.reopen();
    working
}

/// The device's connection breaks after so many commits. Returns the working one, for [`repair`].
fn break_after(device: &mut Device, commits: usize) -> Arc<dyn Remote> {
    let mut broken = Wrapped::new(device.remote.clone());
    broken.commits = AtomicUsize::new(commits);
    replace_remote(device, broken)
}

/// The server applies the device's commits, and its answers are lost.
fn lose_answers(device: &mut Device) -> Arc<dyn Remote> {
    let mut broken = Wrapped::new(device.remote.clone());
    broken.lose_answers = true;
    replace_remote(device, broken)
}

fn repair(device: &mut Device, working: Arc<dyn Remote>) {
    device.remote = working;
    device.reopen();
}

/// The device does not reach the server.
fn cut_off(device: &mut Device) -> Arc<dyn Remote> {
    let mut broken = Wrapped::new(device.remote.clone());
    broken.offline = true;
    replace_remote(device, broken)
}

/// Asks the device's cycle to end at the `nth` step which `matches`.
fn interrupt_at(
    device: &mut Device,
    nth: usize,
    matches: impl Fn(&Step<'_>) -> bool + Send + Sync + 'static,
) {
    let interrupt = device.engine().interrupt_handle();
    let seen = AtomicUsize::new(0);
    device.observe(move |step: Step<'_>| {
        if matches(&step) && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth {
            interrupt.request();
        }
    });
}

/// Runs `work` and ends it at the `nth` step which `matches`, as when the app ends there.
fn stopped(
    device: &mut Device,
    nth: usize,
    matches: impl Fn(&Step<'_>) -> bool + Send + Sync + 'static,
    work: impl FnOnce(&mut Engine),
) {
    let seen = AtomicUsize::new(0);
    device.observe(move |step: Step<'_>| {
        if matches(&step) && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth {
            resume_unwind(Box::new(()));
        }
    });
    let result = catch_unwind(AssertUnwindSafe(|| work(device.engine())));
    assert!(result.is_err(), "the step was not passed");
    device.reopen();
}

/// The folder's information, as a device gets it.
fn info(rig: &Rig) -> FolderInfo {
    let folders = rig.remote().folders().expect("folders");
    folders
        .into_iter()
        .find(|f| f.id == rig.folder)
        .expect("the folder")
}

/// Every entry of the history, the newest first.
fn history(rig: &Rig) -> Vec<Change> {
    let mut all = Vec::new();
    let mut before = None;
    loop {
        let page = rig
            .remote()
            .history(&rig.folder, before.as_deref())
            .expect("history");
        all.extend(page.changes);
        match page.next {
            Some(next) => before = Some(next),
            None => return all,
        }
    }
}

/// The files of an entry of the history, by path.
fn changed_files(rig: &Rig, change: &Change) -> Vec<ChangedFile> {
    let mut all = Vec::new();
    let mut after = None;
    loop {
        let page = rig
            .remote()
            .change(&rig.folder, &change.id, after.as_deref())
            .expect("change");
        all.extend(page.files);
        match page.next {
            Some(next) => after = Some(next),
            None => return all,
        }
    }
}

fn actions(rig: &Rig, change: &Change) -> Vec<(String, FileAction)> {
    changed_files(rig, change)
        .into_iter()
        .map(|f| (f.path, f.action))
        .collect()
}

fn counts(change: &Change) -> (u64, u64, u64, u64) {
    let counts = change.counts;
    (counts.added, counts.changed, counts.deleted, counts.moved)
}

/// Takes an entry of the history back, or one file of it, or the folder to right after it.
fn revert(rig: &Rig, change: &Change, mode: RevertMode, path: Option<&str>) -> RevertResponse {
    let request = RevertRequest {
        mode,
        path: path.map(str::to_owned),
        preview: false,
    };
    let remote = rig.remote();
    let preview = remote
        .revert_change(
            &rig.folder,
            &change.id,
            &RevertRequest {
                preview: true,
                ..request.clone()
            },
        )
        .expect("count");
    let before = rig.share();
    assert_eq!(before, rig.share(), "counting changes nothing");
    let done = remote
        .revert_change(&rig.folder, &change.id, &request)
        .expect("revert");
    assert_eq!(
        (done.reverted, done.skipped, done.failed),
        (preview.reverted, preview.skipped, 0),
        "as counted"
    );
    done
}

/// Later than what a device's changes are added to.
fn let_time_pass(rig: &Rig) {
    rig.server.age_history(&rig.folder, APPEND_SYNC_MS + 60_000);
}

/// 1: however much is deleted or rewritten, it is applied; one operation brings it back on every
/// device.
pub fn large_changes_are_applied_and_can_be_undone(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 100, "content");
    a.sync_ok();
    b.sync_ok();
    let before = a.files();
    let_time_pass(&rig);

    for i in 0..50 {
        a.remove(&format!("f{i:03}.md"));
    }
    assert_eq!(a.sync_ok().deleted_remote, 50);
    assert_eq!(b.sync_ok().deleted_local, 50);
    let entry = history(&rig).remove(0);
    assert_eq!(counts(&entry), (0, 0, 50, 0));
    assert_eq!(entry.author.device, "a");
    let done = revert(&rig, &entry, RevertMode::Undo, None);
    assert_eq!((done.reverted, done.skipped), (50, 0));
    a.sync_ok();
    b.sync_ok();
    assert_eq!(a.files(), before);
    assert_eq!(b.files(), before);
    assert_eq!(rig.share(), before);

    // Everything overwritten: the old contents come back, and the new stay in the history.
    let_time_pass(&rig);
    numbered(&a, 100, "encrypted");
    assert_eq!(a.sync_ok().uploaded, 100);
    b.sync_ok();
    assert_eq!(b.read("f000.md").as_deref(), Some("encrypted 0"));
    let entry = history(&rig).remove(0);
    assert_eq!(counts(&entry), (0, 100, 0, 0));
    let done = revert(&rig, &entry, RevertMode::Undo, None);
    assert_eq!((done.reverted, done.skipped), (100, 0));
    a.sync_ok();
    b.sync_ok();
    assert_eq!(a.files(), before);
    assert_eq!(b.files(), before);
    assert_eq!(rig.share(), before);
    assert!(rig.server_has("encrypted 0"));
    assert!(rig.server_has("encrypted 99"));
    assert!(rig.conflicts().is_empty());
}

/// 1: what a device sends close together is one entry: taking it back returns to before all of
/// it, and what was in between comes back from the versions of each file.
pub fn sends_of_one_entry_are_taken_back_together(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 40, "content");
    a.sync_ok();
    b.sync_ok();
    let start = a.files();
    let_time_pass(&rig);
    numbered(&a, 40, "first");
    a.sync_ok();
    numbered(&a, 40, "second");
    a.sync_ok();
    b.sync_ok();
    let entries = history(&rig);
    assert_eq!(entries.len(), 2);
    assert_eq!(counts(&entries[0]), (0, 40, 0, 0));
    let done = revert(&rig, &entries[0], RevertMode::Undo, None);
    assert_eq!((done.reverted, done.skipped), (40, 0));
    a.sync_ok();
    b.sync_ok();
    assert_eq!(a.files(), start);
    assert_eq!(b.files(), start);
    assert_eq!(rig.share(), start);

    let path = "f000.md";
    let remote = rig.remote();
    let versions = remote.versions(&rig.folder, path).expect("versions");
    let wanted = hash::hash_bytes(b"first 0");
    let between = versions
        .iter()
        .find(|v| v.content.as_ref().is_some_and(|c| c.hash == wanted))
        .expect("the version in between");
    let request = RestoreRequest {
        path: path.into(),
        version: between.version.clone(),
        current_version: versions
            .iter()
            .find(|v| v.current)
            .map(|v| v.version.clone()),
    };
    remote.restore(&rig.folder, &request).expect("restore");
    a.sync_ok();
    assert_eq!(a.read(path).as_deref(), Some("first 0"));
    assert!(in_history(&rig, path, "second 0"));
}

/// What the folder leaves out now stays where it is when changes are taken back: excluding never
/// deletes.
pub fn taking_back_leaves_what_is_excluded(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("a.md", "a");
    a.sync_ok();
    let first = history(&rig).remove(0);
    let_time_pass(&rig);
    a.write("private/diary.md", "secret");
    a.write("b.md", "b");
    a.sync_ok();
    b.sync_ok();
    let added = history(&rig).remove(0);
    let settings = FolderSettings {
        excludes: vec!["private/".into()],
        ..FolderSettings::default()
    };
    rig.remote()
        .update_folder(
            &rig.folder,
            &UpdateFolder {
                settings,
                base: None,
            },
        )
        .expect("settings");
    let kept = |a: &Device, b: &Device| {
        let on_share = rig.entries().get("private/diary.md").map(|e| e.is_live());
        assert_eq!(on_share, Some(true));
        assert_eq!(a.read("private/diary.md").as_deref(), Some("secret"));
        assert_eq!(b.read("private/diary.md").as_deref(), Some("secret"));
    };

    // the folder as it was after the first entry
    let done = revert(&rig, &first, RevertMode::Point, None);
    assert_eq!((done.reverted, done.removed), (1, 1));
    a.sync_ok();
    b.sync_ok();
    assert!(!a.exists("b.md"));
    kept(&a, &b);

    // and the entry which added them taken back, once what it added is there again
    revert(&rig, &history(&rig)[0], RevertMode::Undo, None);
    a.sync_ok();
    b.sync_ok();
    let done = revert(&rig, &added, RevertMode::Undo, None);
    assert_eq!((done.reverted, done.removed), (1, 1));
    a.sync_ok();
    b.sync_ok();
    assert!(!a.exists("b.md"));
    kept(&a, &b);
}

/// 1: what was read of a file before it was received again is not taken for what is there now.
/// Windows shows two versions of one size and time alike, which would send the old one back.
pub fn a_received_file_is_read_again(server: Server) {
    // b tells files apart as on Windows
    let sync_b = |b: &mut Device| {
        let _as_windows = super::as_on_windows();
        b.sync_ok()
    };
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    // not recent, or a reading is not trusted and the file is read again anyway; in whole
    // seconds, which every file system and the server keep as they are
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("now");
    let time = UNIX_EPOCH + Duration::from_secs(now.as_secs() - 3600);
    let write = |device: &Device, text: &str| {
        device.write("n.md", text);
        device.set_modified("n.md", time);
    };
    a.write("keep.md", "keep");
    write(&a, "one");
    a.sync_ok();
    sync_b(&mut b);
    // reads what it received
    sync_b(&mut b);
    // another version of the same size and time, from a device which is not one of these: a
    // device on Windows would not see it in its own file either
    let content = NewContent {
        hash: hash::hash_bytes(b"two"),
        size: 3,
        executable: false,
        modified_ms: time.duration_since(UNIX_EPOCH).expect("time").as_millis() as i64,
        edit_age_ms: None,
    };
    let remote = rig.remote();
    remote
        .upload(
            &rig.folder,
            &content.hash,
            content.size,
            Box::new(&b"two"[..]),
        )
        .expect("upload");
    let op = Op::Put {
        path: "n.md".into(),
        base: Some(rig.entries()["n.md"].version.clone()),
        content,
    };
    let request = CommitRequest {
        device: "other".into(),
        ops: vec![op],
        allow_mass_change: false,
    };
    remote.commit(&rig.folder, &request).expect("commit");
    assert_eq!(sync_b(&mut b).downloaded, 1);
    let again = sync_b(&mut b);
    assert_eq!(again.uploaded, 0, "{again:?}");
    assert_eq!(b.read("n.md").as_deref(), Some("two"));
    assert_eq!(rig.share().get("n.md").map(String::as_str), Some("two"));

    // the same for a file which is taken away and made again before it is read
    a.sync_ok();
    a.remove("n.md");
    a.sync_ok();
    assert_eq!(sync_b(&mut b).deleted_local, 1);
    write(&b, "new");
    sync_b(&mut b);
    a.sync_ok();
    assert_eq!(a.read("n.md").as_deref(), Some("new"));
    assert_eq!(rig.share().get("n.md").map(String::as_str), Some("new"));
}

/// 1: a file which is rewritten with its size and time put back is sent: the change time of the
/// file system still tells of it.
pub fn a_rewrite_with_the_same_time_is_sent(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("now");
    let time = UNIX_EPOCH + Duration::from_secs(now.as_secs() - 3600);
    a.write("n.md", "one");
    a.set_modified("n.md", time);
    // past the time in which a reading is not trusted, so that the next one is kept
    thread::sleep(Duration::from_millis(2500));
    a.sync_ok();
    a.write("n.md", "two");
    a.set_modified("n.md", time);
    assert_eq!(a.sync_ok().uploaded, 1);
    b.sync_ok();
    assert_eq!(b.read("n.md").as_deref(), Some("two"));
}

/// 2: while the host holds a folder back nothing is sent or changed, also when it starts to do so
/// in the middle of a cycle: a system which hides files makes them look removed.
pub fn a_held_folder_sends_and_deletes_nothing(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("keep.md", "keep");
    a.write("hidden.md", "hidden");
    a.sync_ok();
    b.sync_ok();
    let hold = Arc::new(Mutex::new(None));
    let asked = hold.clone();
    a.gate = Gate::new(move || *asked.lock().expect("hold"));
    a.reopen();
    let set = |to: Option<Hold>| *hold.lock().expect("hold") = to;

    // held from the start
    set(Some(Hold::NoAccess));
    a.remove("hidden.md");
    b.write("new.md", "new");
    b.sync_ok();
    assert_eq!(a.sync().status, Status::Held(Hold::NoAccess));
    assert!(!a.exists("new.md"));
    assert_eq!(rig.share()["hidden.md"], "hidden");
    a.write("hidden.md", "hidden");
    set(None);
    a.sync_ok();
    assert_eq!(a.read("new.md").as_deref(), Some("new"));

    // held while the folder was read: nothing of that reading is used
    a.remove("hidden.md");
    let close = hold.clone();
    a.observe(move |step: Step<'_>| {
        if matches!(step, Step::Scanned) {
            *close.lock().expect("hold") = Some(Hold::NoAccess);
        }
    });
    assert_eq!(a.sync().status, Status::Held(Hold::NoAccess));
    assert_eq!(rig.share()["hidden.md"], "hidden");

    // and before a change on this device
    a.write("hidden.md", "hidden");
    set(None);
    a.reopen();
    b.remove("keep.md");
    b.sync_ok();
    let close = hold.clone();
    a.observe(move |step: Step<'_>| {
        if matches!(step, Step::Scanned) {
            *close.lock().expect("hold") = Some(Hold::Waiting);
        }
    });
    assert_eq!(a.sync().status, Status::Held(Hold::Waiting));
    assert!(a.exists("keep.md"));
    set(None);
    a.reopen();
    a.sync_ok();
    assert!(!a.exists("keep.md"));
    converge(&rig, &mut [&mut a, &mut b]);
}

/// A gate which holds a folder back once a content is on its way: the first questions of the
/// transfer are answered "go on", so that it stops in the middle.
struct OnTheWay {
    /// The next content which is on its way is held back.
    armed: Arc<AtomicBool>,
    left: Arc<Mutex<Option<u32>>>,
}

impl OnTheWay {
    fn hold_the_next(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn release(&self) {
        *self.left.lock().expect("left") = None;
    }
}

fn held_on_the_way(device: &mut Device, hold: Hold) -> OnTheWay {
    let held = OnTheWay {
        armed: Arc::new(AtomicBool::new(true)),
        left: Arc::default(),
    };
    let (armed, left) = (held.armed.clone(), held.left.clone());
    let asked = left.clone();
    device.gate = Gate::new(move || match asked.lock().expect("left").as_mut() {
        None => None,
        Some(0) => Some(hold),
        Some(left) => {
            *left -= 1;
            None
        }
    });
    device.reopen();
    device.observe(move |step: Step<'_>| {
        if matches!(step, Step::Uploading(_) | Step::Downloading(_))
            && armed.swap(false, Ordering::SeqCst)
        {
            *left.lock().expect("left") = Some(2);
        }
    });
    held
}

/// 2: a folder which is held back while a content is sent or received stops there (a phone which
/// left its Wi-Fi), and the same goes on once it may. A storage which is taken out meanwhile (a
/// card, whose files are sent and received in parts) is taken as a folder which is not found.
pub fn a_hold_ends_a_transfer(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("keep.md", "keep");
    a.sync_ok();
    b.sync_ok();
    b.removable = true;
    let waiting = held_on_the_way(&mut a, Hold::Waiting);
    let absent = held_on_the_way(&mut b, Hold::Absent);
    let held = Status::Held(Hold::Waiting);

    let large = "sent by a, then received\n".repeat(150_000);
    a.write("large.txt", &large);
    assert_eq!(a.sync().status, held);
    assert!(!rig.share().contains_key("large.txt"));
    waiting.release();
    a.sync_ok();
    assert_eq!(b.sync().status, Status::FolderMissing);
    assert!(!b.exists("large.txt"));
    assert_eq!(b.read("keep.md").as_deref(), Some("keep"));
    absent.release();
    b.sync_ok();
    assert_eq!(b.read("large.txt").as_deref(), Some(large.as_str()));

    let other = "sent from the card\n".repeat(150_000);
    b.write("other.txt", &other);
    absent.hold_the_next();
    assert_eq!(b.sync().status, Status::FolderMissing);
    assert!(!rig.share().contains_key("other.txt"));
    assert_eq!(rig.share()["keep.md"], "keep");
    absent.release();
    b.sync_ok();
    waiting.hold_the_next();
    assert_eq!(a.sync().status, held);
    assert!(!a.exists("other.txt"));
    waiting.release();
    a.sync_ok();
    assert_eq!(a.read("other.txt").as_deref(), Some(other.as_str()));
    converge(&rig, &mut [&mut a, &mut b]);
}

/// Android's media store renames a file which another app is writing to
/// `.pending-<digits>-NAME`: meanwhile NAME is neither deleted nor received over.
pub fn a_file_being_written_is_not_deleted(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.media_store = true;
    a.reopen();
    a.write("dcim/photo.jpg", "one");
    a.write("dcim/other.jpg", "other");
    a.sync_ok();
    b.sync_ok();

    let pending = "dcim/.pending-1800000000-photo.jpg";
    a.rename("dcim/photo.jpg", pending);
    a.write(pending, "half");
    a.sync_ok();
    assert_eq!(rig.share()["dcim/photo.jpg"], "one");
    b.write("dcim/photo.jpg", "from b");
    b.sync_ok();
    a.sync_ok();
    assert!(!a.exists("dcim/photo.jpg"));
    assert_eq!(rig.share()["dcim/photo.jpg"], "from b");

    // written: it has its name again, with what it had before
    a.write(pending, "one");
    a.rename(pending, "dcim/photo.jpg");
    a.sync_ok();
    assert_eq!(a.read("dcim/photo.jpg").as_deref(), Some("from b"));

    // and one which is removed while it is written is removed
    a.rename("dcim/photo.jpg", pending);
    a.sync_ok();
    a.remove(pending);
    a.sync_ok();
    assert!(!rig.share().contains_key("dcim/photo.jpg"));
    b.sync_ok();
    assert!(!b.exists("dcim/photo.jpg"));
    converge(&rig, &mut [&mut a, &mut b]);
}

/// 2: emptying the whole folder waits for a person; "apply" sends it, and the other devices ask
/// in turn.
pub fn emptied_folder_can_be_applied(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 100, "content");
    a.sync_ok();
    b.sync_ok();
    for i in 0..100 {
        a.remove(&format!("f{i:03}.md"));
    }
    let change = needs_confirm(&a.sync());
    assert_eq!(change.direction, Direction::Outgoing);
    assert_eq!((change.counts.deleted, change.counts.total), (100, 100));
    needs_confirm(&a.sync()); // it stays stopped
    assert_eq!(rig.share().len(), 100);
    let paths = a.engine().pending_paths(&change.token).expect("paths");
    assert_eq!(paths.len(), 100);
    assert!(paths.iter().all(|p| p.deleted));
    assert_eq!(
        (paths[0].path.as_str(), paths[99].path.as_str()),
        ("f000.md", "f099.md")
    );
    a.engine().approve(&change.token).expect("approve");
    assert_eq!(a.sync_ok().deleted_remote, 100);
    assert!(rig.share().is_empty());
    let change = needs_confirm(&b.sync());
    assert_eq!(change.direction, Direction::Incoming);
    assert_eq!(b.files().len(), 100);
    b.engine().approve(&change.token).expect("approve");
    assert_eq!(b.sync_ok().deleted_local, 100);
    converge(&rig, &mut [&mut a, &mut b]);
}

/// 2: a device can refuse that the others emptied the folder: its own files become current
/// again.
pub fn incoming_deletions_can_be_refused(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 80, "content");
    a.sync_ok();
    b.sync_ok();
    let before = b.files();
    for i in 0..80 {
        a.remove(&format!("f{i:03}.md"));
    }
    let change = needs_confirm(&a.sync());
    a.engine().approve(&change.token).expect("approve");
    a.sync_ok();
    let change = needs_confirm(&b.sync());
    assert_eq!(change.counts.deleted, 80);
    let report = b.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate, "{report:?}");
    assert_eq!(b.files(), before);
    assert_eq!(rig.share(), before);
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.files(), before);
}

/// A device's changes close in time are one entry of the history, whatever they are.
pub fn changes_close_in_time_are_one_entry(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("x.md", "x1");
    a.sync_ok();
    a.write("y.md", "y1");
    a.sync_ok();
    let entries = history(&rig);
    assert_eq!(entries.len(), 1);
    assert_eq!(counts(&entries[0]), (2, 0, 0, 0));
    assert_eq!(entries[0].kind, ChangeKind::Sync);

    // another device in between
    b.sync_ok();
    b.write("x.md", "x2");
    b.sync_ok();
    a.sync_ok();
    a.write("z.md", "z1");
    a.sync_ok();
    let entries = history(&rig);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[1].author.device, "b");
    assert_eq!(counts(&entries[1]), (0, 1, 0, 0));

    // later
    let_time_pass(&rig);
    a.write("w.md", "w1");
    a.sync_ok();
    assert_eq!(history(&rig).len(), 4);

    // one which comes and goes, and one edited again, keep their versions
    a.write("tmp.md", "came and went");
    a.sync_ok();
    a.remove("tmp.md");
    a.sync_ok();
    a.write("w.md", "w2");
    a.sync_ok();
    a.write("w.md", "w3");
    a.sync_ok();
    let entries = history(&rig);
    assert_eq!(entries.len(), 4);
    assert_eq!(
        actions(&rig, &entries[0]),
        [
            ("tmp.md".to_owned(), FileAction::Deleted),
            ("w.md".to_owned(), FileAction::Added),
        ]
    );
    assert!(in_history(&rig, "tmp.md", "came and went"));
    assert!(in_history(&rig, "w.md", "w2"));

    // a choice of a version is an entry of its own
    let remote = rig.remote();
    let versions = remote.versions(&rig.folder, "w.md").expect("versions");
    let first = hash::hash_bytes(b"w1");
    let first = versions
        .iter()
        .find(|v| v.content.as_ref().is_some_and(|c| c.hash == first))
        .expect("the first version");
    let request = RestoreRequest {
        path: "w.md".into(),
        version: first.version.clone(),
        current_version: versions
            .iter()
            .find(|v| v.current)
            .map(|v| v.version.clone()),
    };
    remote.restore(&rig.folder, &request).expect("restore");
    let entries = history(&rig);
    assert_eq!(entries.len(), 5);
    assert_eq!(entries[0].kind, ChangeKind::Version);
}

/// An entry is taken back with its moves and folders, and what changed since stays.
pub fn an_entry_is_taken_back(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("keep.md", "keep");
    a.write("dir/one.md", "one");
    a.write("dir/two.md", "two");
    a.write("moved/m.md", "moved content");
    a.sync_ok();
    b.sync_ok();
    let before = a.files();
    let_time_pass(&rig);

    a.remove("dir");
    a.rename("moved/m.md", "elsewhere/m.md");
    a.write("keep.md", "changed");
    a.write("new.md", "new");
    a.sync_ok();
    b.sync_ok();
    let entry = history(&rig).remove(0);
    assert_eq!(counts(&entry), (1, 1, 2, 1));
    let files = changed_files(&rig, &entry);
    let moved = files.iter().find(|f| f.action == FileAction::Moved);
    assert_eq!(
        moved.and_then(|f| f.from.as_deref()),
        Some("moved/m.md"),
        "{files:?}"
    );

    b.write("new.md", "edited since");
    b.sync_ok();
    let done = revert(&rig, &entry, RevertMode::Undo, None);
    assert_eq!((done.reverted, done.skipped), (4, 1));
    a.sync_ok();
    b.sync_ok();
    let mut expected = before.clone();
    expected.insert("new.md".into(), "edited since".into());
    assert_eq!(rig.share(), expected);
    assert_eq!(a.files(), expected);
    assert_eq!(b.files(), expected);
    assert!(a.exists("dir") && b.exists("dir"));
    assert!(!a.exists("elsewhere"), "the folder which came with it");
    let undone = history(&rig).remove(0);
    assert_eq!(undone.kind, ChangeKind::Undo);
    assert!(undone.target_ms.is_some());

    // and the taking back can be taken back
    revert(&rig, &undone, RevertMode::Undo, None);
    a.sync_ok();
    b.sync_ok();
    assert!(!a.exists("dir") && a.exists("elsewhere/m.md"));
    assert_eq!(a.read("keep.md").as_deref(), Some("changed"));
    assert_eq!(a.files(), b.files());
    converge(&rig, &mut [&mut a, &mut b]);
}

/// The folder is put back to right after an entry, and one file to before an entry.
pub fn a_folder_is_put_back_to_a_point(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.write("x.md", "x1");
    a.sync_ok();
    let_time_pass(&rig);
    a.write("x.md", "x2");
    a.write("y.md", "y");
    a.sync_ok();
    let_time_pass(&rig);
    a.remove("x.md");
    a.sync_ok();
    let entries = history(&rig);
    assert_eq!(entries.len(), 3);
    let (second, first) = (entries[1].clone(), entries[2].clone());

    let done = revert(&rig, &first, RevertMode::Point, None);
    assert_eq!(done.reverted, 2);
    a.sync_ok();
    assert_eq!(a.files(), map(&[("x.md", "x1")]));

    // which can be taken back as any other
    let point = history(&rig).remove(0);
    assert_eq!(point.kind, ChangeKind::Point);
    revert(&rig, &point, RevertMode::Undo, None);
    a.sync_ok();
    assert_eq!(a.files(), map(&[("y.md", "y")]));

    // one file to before an entry, whatever happened since
    let done = revert(&rig, &second, RevertMode::File, Some("x.md"));
    assert_eq!(done.reverted, 1);
    a.sync_ok();
    assert_eq!(a.files(), map(&[("x.md", "x1"), ("y.md", "y")]));
    assert!(rig.conflicts().is_empty());
}

/// The other devices see how each device stands.
pub fn devices_report_how_they_stand(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    let device = |name: &str| info(&rig).devices.into_iter().find(|d| d.id == name);
    let status = |name: &str| device(name).map(|d| (d.status, d.pending));
    a.write("x.md", "x");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(status("a"), Some((DeviceStatus::Latest, 0)));
    assert_eq!(status("b"), Some((DeviceStatus::Latest, 0)));
    assert_eq!(device("a").map(|d| d.name), Some("a".into()));

    a.write("y.md", "y");
    a.write("z.md", "z");
    a.sync_ok();
    assert_eq!(status("a"), Some((DeviceStatus::Latest, 0)));
    assert_eq!(status("b"), Some((DeviceStatus::Behind, 2)));
    b.engine().set_paused(true).expect("pause");
    b.sync();
    assert_eq!(status("b"), Some((DeviceStatus::Paused, 2)));
    b.engine().set_paused(false).expect("resume");
    b.sync_ok();
    assert_eq!(status("b"), Some((DeviceStatus::Latest, 0)));
    assert!(device("b").and_then(|d| d.synced_ms).is_some());

    b.take_engine().remove().expect("remove");
    assert_eq!(status("b"), None);
    assert!(status("a").is_some());
}

/// What the share holds is listed, to choose where a sync folder is.
pub fn share_entries_are_listed(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.write("one.md", "1");
    a.write("d/two.md", "22");
    a.sync_ok();
    let path = info(&rig).path;
    let remote = rig.remote();
    let listed = |path: &str| -> Vec<(String, bool, u64)> {
        remote
            .share_entries(path)
            .expect("entries")
            .into_iter()
            .map(|e| (e.name, e.dir, e.size))
            .collect()
    };
    assert!(listed("").contains(&(path.clone(), true, 0)));
    assert_eq!(
        listed(&path),
        [("d".to_owned(), true, 0), ("one.md".to_owned(), false, 1)]
    );
    assert_eq!(
        listed(&format!("{path}/d")),
        [("two.md".to_owned(), false, 2)]
    );
    assert!(listed(&format!("{path}/none")).is_empty());
    assert!(remote.share_entries("../outside").is_err());

    // a folder which is removed for all devices is named
    assert!(remote.removed_folders().expect("removed").is_empty());
    remote.delete_folder(&rig.folder).expect("delete");
    assert_eq!(
        remote.removed_folders().expect("removed"),
        std::slice::from_ref(&rig.folder)
    );
    assert!(remote.folders().expect("folders").is_empty());
}

/// 21: the list of what is not synchronised is edited for all devices; nothing is deleted by it.
pub fn an_edited_exclude_list_is_used(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("x.md", "x");
    a.write("t.tmp", "temporary");
    a.sync_ok();
    assert!(!rig.share().contains_key("t.tmp"));
    let update = |ignore: Option<&[&str]>| {
        let settings = FolderSettings {
            ignore: ignore.map(|l| l.iter().map(|p| (*p).to_owned()).collect()),
            ..FolderSettings::default()
        };
        rig.remote()
            .update_folder(
                &rig.folder,
                &UpdateFolder {
                    settings,
                    base: None,
                },
            )
            .expect("settings")
            .settings
    };

    update(Some(&[]));
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.read("t.tmp").as_deref(), Some("temporary"));
    // an app which does not know the list leaves it
    assert_eq!(update(None).ignore, Some(Vec::new()));

    let settings = update(Some(&["*.tmp", "private/"]));
    assert_eq!(settings.excludes, ["private/"]);
    a.remove("t.tmp");
    a.write("private/p.md", "p");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(
        rig.share().get("t.tmp").map(String::as_str),
        Some("temporary")
    );
    assert!(b.exists("t.tmp"));
    assert!(!rig.share().contains_key("private/p.md"));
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

/// 6: the process ends at each step in turn, without any clean-up; the next run completes without
/// loss. `child` is the name of the test which runs [`super::crash_child`].
pub fn killed_at_every_step(server: Server, child: &str) {
    let url = server.url();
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
    // the server went back: nothing here is replaced without a confirmation
    let change = needs_confirm(&a.sync());
    assert_eq!(change.direction, Direction::Incoming);
    assert_eq!((change.counts.deleted, change.counts.changed), (0, 1));
    assert_eq!(a.read("old.md").as_deref(), Some("old v2"));
    // "undo": what is here stays
    let report = a.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate, "{report:?}");
    for device in [&mut a, &mut b] {
        let report = device.sync_ok();
        assert_eq!((report.deleted_local, report.deleted_remote), (0, 0));
        assert_eq!(device.read("after.md").as_deref(), Some("after"));
        assert_eq!(device.read("old.md").as_deref(), Some("old v2"));
    }
    converge(&rig, &mut [&mut a, &mut b]);
    assert!(a.exists("deleted_later.md"), "a deletion the server forgot");
    for content in ["old v0", "old v2", "after"] {
        assert!(kept(content, &rig, &[&a, &b]), "{content}");
    }

    // "apply": the server's content is taken, and the other is kept
    let snapshot = rig.server.snapshot();
    a.write("old.md", "old v3");
    a.sync_ok();
    b.sync_ok();
    rig.server.restore(snapshot);
    let change = needs_confirm(&b.sync());
    assert_eq!(b.read("old.md").as_deref(), Some("old v3"));
    b.engine().approve(&change.token).expect("approve");
    b.sync_ok();
    assert_eq!(b.read("old.md").as_deref(), Some("old v2"));
    assert!(kept("old v3", &rig, &[&a, &b]));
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

        // names which Windows keeps for devices
        let devices = ["COM0", "lpt\u{b9}.txt", "conin$"];
        for name in devices {
            a.write(name, "x");
        }
        let report = a.sync_ok();
        for name in devices {
            assert!(
                has_problem(&report, name, &ProblemKind::InvalidName),
                "{name}"
            );
        }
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

    // a change of folders only is a change
    a.mkdir("only");
    assert!(a.sync_ok().changed());
    assert!(b.sync_ok().changed());

    // a kept folder which is removed by hand is forgotten
    a.write("k/f.md", "f");
    a.sync_ok();
    b.sync_ok();
    b.write("k/.DS_Store", "junk");
    a.remove("k");
    a.sync_ok();
    b.sync_ok();
    b.remove("k");
    b.sync_ok();
    b.mkdir("k");
    b.sync_ok();
    assert!(b.exists("k"), "a folder made anew stays");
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
    let files = a.files();
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(files.get("n.md").map(String::as_str), Some("a3"));
    // the server chooses what else is in the name of the copy
    let copy = files.iter().find(|(path, _)| path.starts_with("n (b "));
    assert_eq!(copy.map(|(_, c)| c.as_str()), Some("b3"), "{files:?}");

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
            .update_folder(
                &rig.folder,
                &UpdateFolder {
                    settings,
                    base: None,
                },
            )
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

/// What one device leaves out stays where it is, on the others and on the server, however the
/// device changes what it leaves out.
pub fn excluding_on_a_device_does_not_delete(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    let on_share = |path: &str| rig.share().get(path).cloned();
    a.write("videos/v.mp4", "v");
    a.write("x.md", "x");
    a.sync_ok();
    b.sync_ok();

    // changed and deleted here while it is left out: nothing of that is sent
    a.leave_out(&["*.mp4"]);
    a.sync_ok();
    assert!(a.exists("videos/v.mp4"));
    a.write("videos/v.mp4", "changed on a only");
    a.sync_ok();
    assert_eq!(on_share("videos/v.mp4").as_deref(), Some("v"));
    a.remove("videos/v.mp4");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(on_share("videos/v.mp4").as_deref(), Some("v"));
    assert_eq!(b.read("videos/v.mp4").as_deref(), Some("v"));
    // changed elsewhere: not received
    b.write("videos/v.mp4", "changed on b");
    b.sync_ok();
    a.reopen();
    a.sync_ok();
    assert!(!a.exists("videos/v.mp4"));
    a.leave_out(&[]);
    a.sync_ok();
    assert_eq!(a.read("videos/v.mp4").as_deref(), Some("changed on b"));
    converge(&rig, &mut [&mut a, &mut b]);

    // deleted elsewhere while it is left out: this device keeps its file, and taking it back in
    // sends it again
    a.leave_out(&["*.mp4"]);
    a.sync_ok();
    b.remove("videos/v.mp4");
    b.sync_ok();
    a.sync_ok();
    assert!(a.exists("videos/v.mp4"));
    a.leave_out(&[]);
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(b.read("videos/v.mp4").as_deref(), Some("changed on b"));

    // a folder deleted here which holds what is left out: what is synchronised in it goes, the
    // folder and the rest stay, and this device does not make it again
    a.leave_out(&["*.mp4"]);
    a.sync_ok();
    b.write("clips/c.mp4", "clip");
    b.write("clips/c.md", "about it");
    b.sync_ok();
    a.sync_ok();
    assert!(a.exists("clips/c.md") && !a.exists("clips/c.mp4"));
    a.remove("clips");
    a.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert!(!a.exists("clips"));
    assert_eq!(on_share("clips/c.md"), None);
    assert_eq!(on_share("clips/c.mp4").as_deref(), Some("clip"));
    assert_eq!(b.read("clips/c.mp4").as_deref(), Some("clip"));
    a.leave_out(&[]);
    a.sync_ok();
    assert_eq!(a.read("clips/c.mp4").as_deref(), Some("clip"));
    converge(&rig, &mut [&mut a, &mut b]);

    // a folder deleted elsewhere which holds what is left out here: it stays here only
    a.leave_out(&["*.mp4"]);
    a.write("docs/d.md", "d");
    a.write("docs/local.mp4", "here only");
    a.sync_ok();
    b.sync_ok();
    assert!(!b.exists("docs/local.mp4"));
    b.remove("docs");
    b.sync_ok();
    a.sync_ok();
    a.sync_ok();
    b.sync_ok();
    assert!(!a.exists("docs/d.md"));
    assert_eq!(a.read("docs/local.mp4").as_deref(), Some("here only"));
    assert!(!b.exists("docs"));

    // all that is synchronised deleted: the sync folder is not empty with what is left out
    let synced: Vec<String> = a.files().into_keys().collect();
    for path in synced.iter().filter(|p| !p.ends_with(".mp4")) {
        a.remove(path);
    }
    a.sync_ok();
    assert_eq!(on_share("x.md"), None);
    assert!(on_share("videos/v.mp4").is_some());
}

/// The folder's list becomes these lines, under this handling of conflicts.
fn write_list(rig: &Rig, conflict: ConflictPolicy, lines: &[&str]) {
    let settings = FolderSettings {
        conflict,
        ignore: Some(lines.iter().map(|l| (*l).to_owned()).collect()),
        ..FolderSettings::default()
    };
    let request = UpdateFolder {
        settings,
        base: None,
    };
    rig.remote()
        .update_folder(&rig.folder, &request)
        .expect("settings");
}

/// Lines with a condition leave out on their devices only. Adding and removing them, and renaming
/// a device, delete nothing, and what is taken back in brings no old content over a newer one.
pub fn conditions_delete_nothing(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    b.becomes(Platform::Android, Some("b"));
    let on_share = || rig.share().get("videos/v.mp4").cloned();
    let list = |lines: &[&str]| write_list(&rig, ConflictPolicy::Manual, lines);
    let video = "videos/v.mp4";
    a.write(video, "v");
    a.write("x.md", "x");
    a.sync_ok();
    b.sync_ok();

    // left out on the phone: it keeps its file, and takes nothing of what changes elsewhere
    list(&["android: videos/"]);
    a.sync_ok();
    b.sync_ok();
    a.write(video, "v2");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.read(video).as_deref(), Some("v"));
    assert_eq!(on_share().as_deref(), Some("v2"));

    // taken back in: the phone's file did not change, so it takes the newer one
    list(&[]);
    b.sync_ok();
    assert_eq!(b.read(video).as_deref(), Some("v2"));
    assert_eq!(on_share().as_deref(), Some("v2"));
    assert!(rig.conflicts().is_empty());
    converge(&rig, &mut [&mut a, &mut b]);

    // changed on the phone only, and the device renamed: the phone's content is sent
    list(&["@b: videos/"]);
    b.sync_ok();
    b.write(video, "from the phone");
    b.sync_ok();
    assert_eq!(on_share().as_deref(), Some("v2"));
    // the name Pinohub joins the tailnet with is no other name
    b.becomes(Platform::Android, Some("pinohub-b"));
    b.sync_ok();
    assert_eq!(on_share().as_deref(), Some("v2"));
    b.becomes(Platform::Android, Some("renamed"));
    b.sync_ok();
    assert_eq!(on_share().as_deref(), Some("from the phone"));
    assert!(rig.conflicts().is_empty());
    converge(&rig, &mut [&mut a, &mut b]);

    // changed on both sides while left out: the shared one stays, and both are kept
    list(&["android: videos/"]);
    b.sync_ok();
    b.write(video, "the phone's own");
    a.write(video, "newer");
    a.sync_ok();
    list(&[]);
    b.sync_ok();
    assert_eq!(on_share().as_deref(), Some("newer"));
    assert_eq!(b.read(video).as_deref(), Some("newer"));
    assert!(rig.server_has("the phone's own"));
    assert_eq!(rig.conflicts().len(), 1);

    // deleted elsewhere while left out: the phone's file is sent again, not removed
    list(&["android: videos/"]);
    b.sync_ok();
    a.remove(video);
    a.sync_ok();
    b.sync_ok();
    assert!(b.exists(video));
    list(&[]);
    b.sync_ok();
    a.sync_ok();
    assert_eq!(a.read(video).as_deref(), Some("newer"));

    // deleted on the phone while left out: received again, not deleted elsewhere
    list(&["android: videos/"]);
    b.sync_ok();
    b.remove(video);
    b.sync_ok();
    list(&[]);
    b.sync_ok();
    a.sync_ok();
    assert_eq!(on_share().as_deref(), Some("newer"));
    assert_eq!(b.read(video).as_deref(), Some("newer"));

    // while the name is not known, the lines of a name leave out
    list(&["@other: videos/"]);
    b.becomes(Platform::Android, None);
    a.write(video, "while unknown");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.read(video).as_deref(), Some("newer"));
    b.becomes(Platform::Android, Some("renamed"));
    b.sync_ok();
    assert_eq!(b.read(video).as_deref(), Some("while unknown"));
    converge(&rig, &mut [&mut a, &mut b]);

    // what a device leaves out by itself is not of the list: nobody else's edit of it takes it in
    a.leave_out(&["*.mp4"]);
    a.sync_ok();
    a.write(video, "only here");
    list(&["android: /other/"]);
    a.sync_ok();
    list(&[]);
    a.sync_ok();
    assert_eq!(on_share().as_deref(), Some("while unknown"));
    assert_eq!(a.read(video).as_deref(), Some("only here"));
}

/// A file which was left out before a device ever had it in common is not sent over the shared
/// one when it is taken back in, however new its time is.
pub fn an_old_copy_left_out_does_not_win(server: Server) {
    let rig = Rig::with(server, latest());
    let mut a = rig.device("a");
    a.write("videos/v.mp4", "shared");
    a.sync_ok();
    write_list(&rig, ConflictPolicy::Latest, &["@c: videos/"]);
    let mut c = rig.device("c");
    c.write("videos/v.mp4", "old copy");
    c.sync_ok();
    write_list(&rig, ConflictPolicy::Latest, &[]);
    c.sync_ok();
    assert_eq!(c.read("videos/v.mp4").as_deref(), Some("shared"));
    assert!(rig.server_has("old copy"));
    converge(&rig, &mut [&mut a, &mut c]);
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

/// An approval covers the change which was shown, once.
pub fn confirmation_covers_only_what_was_shown(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    numbered(&a, 40, "content");
    a.sync_ok();
    let empty = |a: &Device| {
        for i in 0..40 {
            a.remove(&format!("f{i:03}.md"));
        }
    };
    empty(&a);
    let first = needs_confirm(&a.sync());
    assert!(matches!(
        a.engine().approve("another"),
        Err(EngineError::Stale)
    ));
    a.engine().approve(&first.token).expect("approve");
    a.sync_ok();
    assert!(rig.share().is_empty());

    numbered(&a, 40, "more");
    a.sync_ok();
    empty(&a);
    let second = needs_confirm(&a.sync());
    assert_ne!(first.token, second.token);
    assert_eq!(rig.share().len(), 40);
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
    let mut engine = runner.stop().expect("engine");
    engine.set_paused(false).expect("resume");

    // a folder which is away when the watching starts is watched once it is back
    let away = rig.scratch("away").join("a");
    fs::rename(&a.root, &away).expect("move away");
    let (send, reports) = mpsc::channel();
    let watch = Triggers {
        interval: None,
        watch: Some(Duration::from_millis(100)),
    };
    let runner = Runner::start(engine, watch, move |report| {
        let _ = send.send(report.expect("sync"));
    });
    runner.sync_now();
    assert_eq!(
        reports.recv_timeout(wait).expect("asked").status,
        Status::FolderMissing
    );
    fs::rename(&away, &a.root).expect("move back");
    runner.sync_now();
    reports.recv_timeout(wait).expect("asked again");
    a.write("z.md", "z");
    let noticed = || loop {
        if reports
            .recv_timeout(wait)
            .expect("a change is noticed")
            .uploaded
            == 1
        {
            break;
        }
    };
    noticed();

    // another folder at the same place (a drive taken out and put back) is watched once a cycle
    // is asked for
    if cfg!(unix) {
        let old = rig.scratch("replaced").join("a");
        fs::rename(&a.root, &old).expect("move away");
        fs::create_dir(&a.root).expect("anew");
        for entry in fs::read_dir(&old).expect("read") {
            let entry = entry.expect("entry");
            fs::rename(entry.path(), a.root.join(entry.file_name())).expect("move in");
        }
        let (done, is_done) = mpsc::channel();
        runner.sync_now();
        runner.run(move |_| {
            let _ = done.send(());
        });
        is_done.recv_timeout(wait).expect("the runner answers");
        a.write("w.md", "w");
        noticed();
    }
    assert!(runner.stop().is_some());
}

/// 1, 14: what is written to the share and not read yet is never overwritten or removed.
pub fn unread_share_writes_are_kept(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("doc.md", "doc v1");
    a.write("gone.md", "gone v1");
    a.write("old.md", "old v1");
    a.write("dir/x.md", "x");
    a.sync_ok();
    a.write("old.md", "old v2");
    a.sync_ok();
    b.sync_ok();

    let smb = |path: &str, content: &str| {
        rig.server
            .share_write_unnoticed(&rig.folder, path, content.as_bytes());
    };
    // a change, a deletion, a new file and a folder's deletion meet writes not read yet
    smb("doc.md", "doc over smb");
    smb("gone.md", "gone over smb");
    smb("new.md", "new over smb");
    smb("dir/added.md", "added over smb");
    smb("Case.md", "case over smb");
    a.write("doc.md", "doc from a");
    a.remove("gone.md");
    a.write("new.md", "new from a");
    a.write("case.md", "case from a");
    a.remove("dir");
    a.sync();

    // the restore of a version
    smb("old.md", "old over smb");
    let remote = rig.remote();
    let versions = remote.versions(&rig.folder, "old.md").expect("versions");
    let current = versions.iter().find(|v| v.current);
    let first = hash::hash_bytes(b"old v1");
    let first = versions
        .iter()
        .find(|v| v.content.as_ref().is_some_and(|c| c.hash == first))
        .expect("the first version");
    let request = RestoreRequest {
        path: "old.md".into(),
        version: first.version.clone(),
        current_version: current.map(|v| v.version.clone()),
    };
    // refused or not, nothing may be lost
    let _ = remote.restore(&rig.folder, &request);

    rig.server.share_notice(&rig.folder);
    a.sync();
    assert_eq!(a.read("case.md").as_deref(), Some("case from a"));
    assert!(rig.server_has("case over smb"));
    a.remove("case.md");
    converge(&rig, &mut [&mut a, &mut b]);
    for content in [
        "doc over smb",
        "doc from a",
        "gone over smb",
        "new over smb",
        "new from a",
        "added over smb",
        "old over smb",
        "old v2",
        "case over smb",
    ] {
        assert!(kept(content, &rig, &[&a, &b]), "{content}");
    }
}

/// Whether the server has a content in the history of a path.
fn in_history(rig: &Rig, path: &str, content: &str) -> bool {
    let wanted = hash::hash_bytes(content.as_bytes());
    let versions = rig.remote().versions(&rig.folder, path).expect("versions");
    versions
        .iter()
        .any(|v| v.content.as_ref().is_some_and(|c| c.hash == wanted))
}

/// 1: rewrites on the share are applied; one operation brings the files back on every device.
pub fn share_rewrites_are_applied_and_can_be_undone(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 40, "content");
    a.sync_ok();
    b.sync_ok();
    let before = a.files();
    for i in 0..40 {
        let path = format!("f{i:03}.md");
        let content = format!("encrypted {i}");
        rig.server
            .share_write_unnoticed(&rig.folder, &path, content.as_bytes());
    }
    rig.server
        .share_write_unnoticed(&rig.folder, "ransom.txt", b"pay");
    rig.server.share_notice(&rig.folder);
    a.sync_ok();
    b.sync_ok();
    assert_eq!(a.read("f000.md").as_deref(), Some("encrypted 0"));
    assert_eq!(b.read("ransom.txt").as_deref(), Some("pay"));

    let entry = history(&rig).remove(0);
    assert_eq!(entry.kind, ChangeKind::Share);
    assert_eq!(counts(&entry), (1, 40, 0, 0));
    let done = revert(&rig, &entry, RevertMode::Undo, None);
    assert_eq!((done.reverted, done.skipped), (41, 0));
    a.sync_ok();
    b.sync_ok();
    assert_eq!(a.files(), before);
    assert_eq!(b.files(), before);
    assert_eq!(rig.share(), before);
    for i in [0, 39] {
        let path = format!("f{i:03}.md");
        assert!(in_history(&rig, &path, &format!("encrypted {i}")), "{path}");
    }
    assert!(in_history(&rig, "ransom.txt", "pay"));
}

/// 2: emptying the folder over the share waits for a person. What is added while it waits is not
/// part of it, and "undo" keeps it.
pub fn an_emptied_share_waits_and_keeps_what_is_added(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 40, "content");
    a.sync_ok();
    b.sync_ok();
    let empty = |extra: Option<&str>| {
        for i in 0..40 {
            let path = format!("f{i:03}.md");
            rig.server.share_delete_unnoticed(&rig.folder, &path);
        }
        if let Some(extra) = extra {
            rig.server.share_delete_unnoticed(&rig.folder, extra);
        }
        rig.server.share_notice(&rig.folder);
    };
    empty(None);
    let shown = needs_confirm(&a.sync());
    assert_eq!(shown.direction, Direction::Share);
    assert_eq!(shown.counts.deleted, 40);
    assert_eq!(rig.share().len(), 40);

    // saved while it waits: what is shown stays as it is
    rig.server
        .share_write_unnoticed(&rig.folder, "new-work.md", b"a day of work");
    rig.server.share_notice(&rig.folder);
    let change = needs_confirm(&a.sync());
    assert_eq!(change.token, shown.token);
    assert_eq!(change.counts, shown.counts);

    let report = a.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate, "{report:?}");
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.read("f000.md").as_deref(), Some("content 0"));
    assert_eq!(a.read("new-work.md").as_deref(), Some("a day of work"));

    // "apply" records it, and each device asks before it takes it
    empty(Some("new-work.md"));
    let change = needs_confirm(&a.sync());
    a.engine().approve(&change.token).expect("approve");
    let change = needs_confirm(&a.sync());
    assert_eq!(change.direction, Direction::Incoming);
    a.engine().approve(&change.token).expect("approve");
    a.sync_ok();
    assert!(a.files().is_empty());
    converge(&rig, &mut [&mut a, &mut b]);
    assert!(in_history(&rig, "new-work.md", "a day of work"));
}

/// 2: files which the folder leaves out stay on the server's record, and do not make an emptied
/// folder look less empty.
pub fn an_emptied_folder_with_left_out_files_waits(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    numbered(&a, 5, "content");
    a.write("attachments/x.bin", "big");
    a.sync_ok();
    let settings = FolderSettings {
        excludes: vec!["attachments/".into()],
        ..FolderSettings::default()
    };
    rig.remote()
        .update_folder(
            &rig.folder,
            &UpdateFolder {
                settings,
                base: None,
            },
        )
        .expect("settings");

    // sent by a device which does not ask by itself
    let ops = (0..5)
        .map(|i| {
            let path = format!("f{i:03}.md");
            let base = rig.entries()[&path].version.clone();
            Op::Delete { path, base }
        })
        .collect();
    let request = CommitRequest {
        device: "a".into(),
        ops,
        allow_mass_change: false,
    };
    let answer = rig.remote().commit(&rig.folder, &request).expect("commit");
    assert_eq!(answer.refused.map(|c| c.deleted), Some(5));

    // deleted on the share
    for i in 0..5 {
        rig.server
            .share_delete_unnoticed(&rig.folder, &format!("f{i:03}.md"));
    }
    rig.server.share_notice(&rig.folder);
    let shown = needs_confirm(&a.sync());
    assert_eq!(
        (shown.direction, shown.counts.deleted),
        (Direction::Share, 5)
    );
    assert!(rig.share().contains_key("f000.md"));
}

/// The server goes back to what it was before both devices' files became `newer`.
fn roll_back_after(rig: &Rig, a: &mut Device, b: &mut Device, count: usize) {
    let snapshot = rig.server.snapshot();
    let old = rig.share();
    numbered(a, count, "newer");
    a.sync_ok();
    b.sync_ok();
    rig.server.restore(snapshot);
    // the share goes back with the database
    for (path, content) in &old {
        let server = &rig.server;
        server.share_write_unnoticed(&rig.folder, path, content.as_bytes());
    }
    rig.server.share_notice(&rig.folder);
}

/// 1, 6: an "undo" which is stopped half way is finished; the rest is not sent or applied.
pub fn interrupted_undo_is_finished(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 60, "content");
    a.sync_ok();
    b.sync_ok();
    let before = a.files();
    let empty = |a: &Device| {
        for i in 0..60 {
            a.remove(&format!("f{i:03}.md"));
        }
    };

    // of this device's own change, as the connection breaks
    empty(&a);
    let change = needs_confirm(&a.sync());
    let mut broken = Wrapped::new(a.remote.clone());
    broken.break_downloads = true;
    let working = replace_remote(&mut a, broken);
    let report = a.engine().revert(&change.token).expect("undo");
    assert!(matches!(report.status, Status::Offline(_)), "{report:?}");
    repair(&mut a, working);
    a.sync_ok();
    assert_eq!(a.files(), before);
    assert_eq!(rig.share(), before);

    // of this device's own change, as the app ends
    empty(&a);
    let change = needs_confirm(&a.sync());
    stopped(
        &mut a,
        30,
        |s| matches!(s, Step::Installed(_)),
        |engine| {
            let _ = engine.revert(&change.token);
        },
    );
    a.sync_ok();
    assert_eq!(a.files(), before);
    assert_eq!(rig.share(), before);

    // of what an earlier state of the server would replace
    roll_back_after(&rig, &mut a, &mut b, 60);
    let newer = b.files();
    let change = needs_confirm(&b.sync());
    assert_eq!(change.direction, Direction::Incoming);
    let working = break_after(&mut b, 40);
    let report = b.engine().revert(&change.token).expect("undo");
    assert!(matches!(report.status, Status::Offline(_)), "{report:?}");
    repair(&mut b, working);
    b.sync_ok();
    assert_eq!(b.files(), newer);
    assert_eq!(rig.share(), newer);
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(a.files(), newer);
    assert!(in_history(&rig, "f059.md", "content 59"));
}

/// 1: "undo" does not overwrite what another device changed after the change was shown.
pub fn undo_keeps_later_edits(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 40, "content");
    a.sync_ok();
    b.sync_ok();
    roll_back_after(&rig, &mut a, &mut b, 40);
    let change = needs_confirm(&b.sync());
    // one which is added after the server went back
    let mut c = rig.device("c");
    c.sync_ok();
    c.write("f000.md", "edited since");
    c.sync_ok();

    let report = b.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::UpToDate, "{report:?}");
    let share = rig.share();
    assert_eq!(
        share.get("f000.md").map(String::as_str),
        Some("edited since")
    );
    assert_eq!(share.get("f001.md").map(String::as_str), Some("newer 1"));
    assert!(rig.server_has("newer 0"));
    let conflicts = rig.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].path, "f000.md");
    converge(&rig, &mut [&mut a, &mut b, &mut c]);
}

/// 6: what a stopped process left aside never keeps the folder from being synchronised.
pub fn leftovers_do_not_stop_sync(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("dir/f.md", "f v1");
    a.write("keep.md", "keep");
    a.sync_ok();
    b.sync_ok();
    a.write("dir/f.md", "f v2");
    a.sync_ok();
    stopped(
        &mut b,
        1,
        |s| matches!(s, Step::MovedAside(_)),
        |engine| {
            let _ = engine.sync_once();
        },
    );
    // and one whose content is not on the server
    let aside = b
        .root
        .join(MARKER_DIR)
        .join("aside")
        .join(hash::hash_bytes(b"another"))
        .join("dir");
    fs::create_dir_all(&aside).expect("folders");
    fs::write(aside.join("g.md"), "never sent").expect("write");
    // then a file takes the place of the folder above them
    b.remove("dir");
    b.write("dir", "a file now");
    b.sync();
    converge(&rig, &mut [&mut a, &mut b]);
    for content in ["a file now", "never sent", "f v2"] {
        assert!(kept(content, &rig, &[&a, &b]), "{content}");
    }
    b.take_engine().remove().expect("remove");
}

/// 9: a rename of the case only, met by an edit of the same file or folder elsewhere.
pub fn case_renames_meet_edits(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    for i in 1..=5 {
        a.write(&format!("projects/{i}.md"), &format!("note {i}"));
    }
    a.write("note.md", "n");
    a.sync_ok();
    b.sync_ok();

    // a renames, b edits
    a.rename("projects", "Projects");
    a.rename("note.md", "Note.md");
    a.sync_ok();
    b.write("projects/1.md", "edited by b");
    b.write("note.md", "n edited by b");
    b.write("projects/new.md", "new by b");
    b.sync();
    converge(&rig, &mut [&mut a, &mut b]);
    let expected = map(&[
        ("Projects/1.md", "edited by b"),
        ("Projects/2.md", "note 2"),
        ("Projects/3.md", "note 3"),
        ("Projects/4.md", "note 4"),
        ("Projects/5.md", "note 5"),
        ("Projects/new.md", "new by b"),
        ("Note.md", "n edited by b"),
    ]);
    assert_eq!(a.files(), expected);

    // a edits, b renames: the names may stay, the edits must
    a.write("Projects/2.md", "edited by a");
    a.write("Note.md", "n edited by a");
    a.sync_ok();
    b.rename("Projects", "PROJECTS");
    b.rename("Note.md", "NOTE.md");
    b.sync();
    converge(&rig, &mut [&mut a, &mut b]);
    let files: BTreeSet<String> = a.files().into_values().collect();
    assert_eq!(a.files().len(), 7, "{:?}", a.files());
    for content in ["edited by a", "n edited by a", "edited by b", "note 3"] {
        assert!(files.contains(content), "{content}");
    }
}

/// 10: contents which a joining device has without knowing what they are based on never take the
/// place of the current ones unchosen, however new the times of the files are.
pub fn old_copies_do_not_win(server: Server) {
    for settings in [latest(), FolderSettings::default()] {
        // `.obsidian` does not conflict
        let conflicts = usize::from(settings.conflict == ConflictPolicy::Manual) * 40;
        let rig = Rig::with(server.clone(), settings);
        let mut a = rig.device("a");
        numbered(&a, 40, "current");
        a.write(".obsidian/app.json", "{current}");
        a.sync_ok();
        let mut b = rig.device("b");
        numbered(&b, 40, "old copy");
        b.write(".obsidian/app.json", "{old}");
        b.sync_ok();
        assert_eq!(rig.share(), a.files());
        assert_eq!(b.files(), a.files());
        assert_eq!(rig.conflicts().len(), conflicts);
        assert!(rig.server_has("old copy 0"));
        assert!(rig.server_has("{old}"));
        assert!(!a.sync_ok().changed());
    }

    // a few files under "latest", and after the state is lost
    let rig = Rig::with(server, latest());
    let mut a = rig.device("a");
    a.write("n.md", "current");
    a.sync_ok();
    let mut b = rig.device("b");
    b.write("n.md", "old copy");
    b.sync_ok();
    assert_eq!(rig.share(), map(&[("n.md", "current")]));
    assert_eq!(b.files(), map(&[("n.md", "current")]));
    assert!(rig.server_has("old copy"));
    b.write("n.md", "edited, then the state was lost");
    a.write("n.md", "newer on the server");
    a.sync_ok();
    b.lose_state();
    b.sync_ok();
    assert_eq!(rig.share(), map(&[("n.md", "newer on the server")]));
    assert!(rig.server_has("edited, then the state was lost"));
}

/// 2: the folder is emptied while files are received: nothing is written there, or deleted.
pub fn folder_emptied_during_a_cycle(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("keep.md", "keep");
    a.sync_ok();
    b.sync_ok();
    numbered(&a, 20, "content");
    a.sync_ok();
    let away = rig.scratch("away").join("b");
    let (root, to) = (b.root.clone(), away.clone());
    // as when a disk is taken out, and the empty folder it was mounted on remains
    b.observe(once(
        |s| matches!(s, Step::Downloaded(_)),
        move || {
            fs::rename(&root, &to).expect("move away");
            fs::create_dir(&root).expect("empty folder");
        },
    ));
    let report = b.sync();
    assert_eq!(report.status, Status::FolderMissing, "{report:?}");
    assert_eq!(fs::read_dir(&b.root).expect("the folder").count(), 0);
    fs::remove_dir(&b.root).expect("remove the empty folder");
    fs::rename(&away, &b.root).expect("move back");
    b.sync_ok();
    converge(&rig, &mut [&mut a, &mut b]);
    assert_eq!(rig.share().len(), 21);
}

/// 4, 6: requests or answers which are lost lead to no deletion and no conflict.
pub fn lost_requests_and_answers(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("keep.md", "keep");
    a.write("n.md", "n");
    a.sync_ok();
    b.sync_ok();

    // b's file never arrives; another device makes the same, and b deletes its own
    b.write("empty.md", "");
    let working = break_after(&mut b, 0);
    assert!(matches!(b.sync().status, Status::Offline(_)));
    repair(&mut b, working);
    a.write("empty.md", "");
    a.sync_ok();
    b.remove("empty.md");
    b.sync_ok();
    assert!(rig.share().contains_key("empty.md"));
    assert_eq!(b.read("empty.md").as_deref(), Some(""));

    // the answer is lost, and another device goes on from what arrived
    b.write("n.md", "from b");
    let working = lose_answers(&mut b);
    assert!(matches!(b.sync().status, Status::Offline(_)));
    repair(&mut b, working);
    a.sync_ok();
    assert_eq!(a.read("n.md").as_deref(), Some("from b"));
    a.write("n.md", "a on top");
    a.sync_ok();
    assert_eq!(b.sync_ok().new_conflicts, 0);
    assert!(rig.conflicts().is_empty());
    assert_eq!(b.read("n.md").as_deref(), Some("a on top"));

    // the deletion of what did arrive is still sent
    b.write("mine.md", "mine");
    let working = lose_answers(&mut b);
    assert!(matches!(b.sync().status, Status::Offline(_)));
    repair(&mut b, working);
    b.remove("mine.md");
    b.sync_ok();
    assert!(!rig.share().contains_key("mine.md"));
    assert!(in_history(&rig, "mine.md", "mine"));
}

/// 9: the choice of a conflict and the restore of a version never make two names which differ only
/// by case, and always end.
pub fn choices_keep_names_apart(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("other.md", "other");
    a.write("Photo.md", "first");
    a.sync_ok();
    a.remove("Photo.md");
    a.sync_ok();
    a.write("photo.md", "second");
    a.sync_ok();
    let remote = rig.remote();
    let first = hash::hash_bytes(b"first");
    let version = remote
        .versions(&rig.folder, "Photo.md")
        .expect("versions")
        .into_iter()
        .find(|v| v.content.as_ref().is_some_and(|c| c.hash == first))
        .expect("the first version")
        .version;
    let request = RestoreRequest {
        path: "Photo.md".into(),
        version,
        current_version: None,
    };
    let restored = remote.restore(&rig.folder, &request);
    assert!(restored.is_err(), "{restored:?}");
    let names: Vec<String> = rig.share().into_keys().collect();
    assert_eq!(names, ["other.md", "photo.md"]);

    b.sync_ok();
    a.write("d/n.md", "base");
    a.sync_ok();
    b.sync_ok();
    a.write("d/n.md", "from a");
    b.write("d/n.md", "from b");
    a.sync_ok();
    b.sync_ok();
    a.remove("d");
    a.write("D/m.md", "m");
    a.sync_ok();
    let open = rig.conflicts();
    assert_eq!(open.len(), 1);
    let (id, folder) = (open[0].id.clone(), rig.folder.clone());
    let (done, is_done) = mpsc::channel();
    thread::spawn(move || {
        let request = ResolveRequest {
            choice: Choice::Both,
            current_version: None,
        };
        let _ = done.send(remote.resolve(&folder, &id, &request));
    });
    let chosen = is_done
        .recv_timeout(Duration::from_secs(30))
        .expect("the choice ends");
    // refused or kept somewhere else: nothing is lost
    if chosen.is_err() {
        assert_eq!(rig.conflicts().len(), 1);
    }
    assert!(rig.server_has("from b"));
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("permissions");
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

/// 10: whose content is taken where a folder which is added differs is the person's choice; the
/// other is kept.
pub fn join_choice_decides_what_differs(server: Server) {
    for settings in [latest(), FolderSettings::default()] {
        let rig = Rig::with(server.clone(), settings);
        let mut a = rig.device("a");
        numbered(&a, 40, "shared");
        a.sync_ok();

        let mut b = rig.device("b");
        numbered(&b, 40, "mine");
        b.engine()
            .set_join_choice(JoinChoice::Download)
            .expect("choose");
        // the choice holds after a restart
        b.reopen();
        b.sync_ok();
        assert_eq!(b.files(), a.files());
        assert_eq!(rig.share(), a.files());
        assert!(rig.conflicts().is_empty());
        assert!(rig.server_has("mine 39"));

        let mut c = rig.device("c");
        numbered(&c, 40, "other");
        c.engine()
            .set_join_choice(JoinChoice::Upload)
            .expect("choose");
        c.sync_ok();
        assert_eq!(rig.share(), c.files());
        assert_eq!(c.read("f000.md").as_deref(), Some("other 0"));
        assert!(rig.conflicts().is_empty());
        assert!(rig.server_has("shared 39"));
        a.sync_ok();
        assert_eq!(a.files(), c.files());

        // it is one of joining: later edits are ordinary changes
        c.engine()
            .set_join_choice(JoinChoice::Download)
            .expect("choose");
        c.write("f000.md", "edited by c");
        c.sync_ok();
        assert_eq!(
            rig.share().get("f000.md").map(String::as_str),
            Some("edited by c")
        );

        // without its state a device joins again, with no choice: the shared content stays
        numbered(&c, 40, "edited offline");
        c.lose_state();
        c.sync_ok();
        assert_eq!(c.files(), rig.share());
        assert_eq!(c.read("f001.md").as_deref(), Some("other 1"));
        assert!(rig.server_has("edited offline 39"));
    }
}

/// 1: what is edited after "undo" was asked for, and before it was done, is not taken back.
pub fn undo_leaves_later_edits(server: Server) {
    // changed files: one is written again while the server is not reached
    let rig = Rig::new(server.clone());
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 60, "content");
    a.sync_ok();
    b.sync_ok();
    roll_back_after(&rig, &mut a, &mut b, 60);
    let change = needs_confirm(&b.sync());
    let working = cut_off(&mut b);
    let report = b.engine().revert(&change.token).expect("undo");
    assert!(matches!(report.status, Status::Offline(_)), "{report:?}");
    assert!(b.engine().undo_waits().expect("undo"));
    b.write("f005.md", "written after the undo");
    repair(&mut b, working);
    b.sync_ok();
    assert!(!b.engine().undo_waits().expect("undo"));
    assert_eq!(b.read("f005.md").as_deref(), Some("written after the undo"));
    assert_eq!(b.read("f006.md").as_deref(), Some("newer 6"));
    assert_eq!(rig.share(), b.files());
    assert!(rig.conflicts().is_empty());

    // deleted files: one is made anew
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    numbered(&a, 60, "content");
    a.sync_ok();
    b.sync_ok();
    for i in 0..60 {
        a.remove(&format!("f{i:03}.md"));
    }
    let change = needs_confirm(&a.sync());
    let working = cut_off(&mut a);
    let report = a.engine().revert(&change.token).expect("undo");
    assert!(matches!(report.status, Status::Offline(_)), "{report:?}");
    a.write("f003.md", "made anew");
    repair(&mut a, working);
    a.sync_ok();
    assert_eq!(a.read("f003.md").as_deref(), Some("made anew"));
    assert_eq!(a.read("f004.md").as_deref(), Some("content 4"));
    assert_eq!(rig.share(), a.files());
    assert!(rig.conflicts().is_empty());
    converge(&rig, &mut [&mut a, &mut b]);
}

/// 6: a cycle can be ended between two files, to pause or to end the app; the next one goes on.
pub fn cycles_end_between_files(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    let downloads = |s: &Step<'_>| matches!(s, Step::Downloading(_));

    // while files are sent
    numbered(&a, 20, "content");
    interrupt_at(&mut a, 3, |s| matches!(s, Step::Uploading(_)));
    assert_eq!(a.sync().status, Status::Interrupted);
    assert!(rig.share().is_empty());
    // for as long as it is asked for
    assert_eq!(a.sync().status, Status::Interrupted);
    a.engine().interrupt_handle().withdraw();
    a.sync_ok();

    // while files are received
    interrupt_at(&mut b, 3, downloads);
    assert_eq!(b.sync().status, Status::Interrupted);
    assert_eq!(b.files().len(), 3);
    b.engine().interrupt_handle().withdraw();
    b.sync_ok();
    assert_eq!(b.files(), a.files());

    // during an "undo"
    numbered(&a, 20, "more");
    a.sync_ok();
    b.sync_ok();
    let before = a.files();
    for i in 0..20 {
        a.remove(&format!("f{i:03}.md"));
    }
    let change = needs_confirm(&a.sync());
    interrupt_at(&mut a, 3, downloads);
    let report = a.engine().revert(&change.token).expect("undo");
    assert_eq!(report.status, Status::Interrupted);
    assert_eq!(a.files().len(), 3);
    a.engine().interrupt_handle().withdraw();
    a.sync_ok();
    assert_eq!(a.files(), before);

    // with a runner: a pause, and then the end, are asked for while a cycle runs
    numbered(&a, 20, "newer");
    a.sync_ok();
    let wait = Duration::from_secs(30);
    // holds the first download until the cycle is asked to end
    let hold = |engine: &mut Engine| {
        let interrupt = engine.interrupt_handle();
        let (reached, is_reached) = mpsc::channel();
        let reached = Mutex::new(reached);
        engine.set_observer(Arc::new(once(downloads, move || {
            let _ = reached.lock().expect("channel").send(());
            let end = Instant::now() + wait;
            while !interrupt.is_requested() && Instant::now() < end {
                thread::sleep(Duration::from_millis(5));
            }
        })));
        is_reached
    };
    let start = |engine: Engine| {
        let (send, reports) = mpsc::channel();
        let runner = Runner::start(engine, Triggers::default(), move |report| {
            let _ = send.send(report.expect("sync"));
        });
        runner.sync_now();
        (runner, reports)
    };
    let mut engine = b.take_engine();
    let is_reached = hold(&mut engine);
    let (runner, reports) = start(engine);
    is_reached.recv_timeout(wait).expect("receiving");
    runner.interrupt_then(|engine| engine.set_paused(true).expect("pause"));
    let report = reports.recv_timeout(wait).expect("the cycle ends");
    assert_eq!(report.status, Status::Interrupted);
    assert_eq!(report.downloaded, 1);
    let report = reports.recv_timeout(wait).expect("paused");
    assert_eq!(report.status, Status::Paused);
    let mut engine = runner.stop().expect("engine");
    engine.set_paused(false).expect("resume");

    let is_reached = hold(&mut engine);
    let (runner, reports) = start(engine);
    is_reached.recv_timeout(wait).expect("receiving");
    let mut engine = runner.stop().expect("engine");
    let report = reports.recv_timeout(wait).expect("the cycle ends");
    assert_eq!(report.status, Status::Interrupted);
    assert_eq!(report.downloaded, 1);
    assert!(!engine.interrupt_handle().is_requested());
    assert_eq!(engine.sync_once().expect("sync").status, Status::UpToDate);
    assert_eq!(b.files(), a.files());
}

/// 4: what the server cannot do is told with its reason, and tried again.
pub fn server_failures_have_a_reason(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    let fail = |device: &mut Device, path: &str, reason: Failure| {
        let mut broken = Wrapped::new(device.remote.clone());
        broken.failing = vec![(path.to_owned(), reason)];
        replace_remote(device, broken)
    };
    a.write("good.md", "good");
    a.write("bad.md", "bad");
    let working = fail(&mut a, "bad.md", Failure::NoSpace);
    let report = a.sync();
    assert_eq!(report.status, Status::Syncing, "{report:?}");
    let reason = ProblemKind::Server(Failure::NoSpace);
    assert!(has_problem(&report, "bad.md", &reason), "{report:?}");
    assert_eq!(rig.share(), map(&[("good.md", "good")]));
    repair(&mut a, working);
    a.sync_ok();
    assert_eq!(rig.share().len(), 2);

    // an "undo" which the server cannot carry out waits, and says why
    numbered(&a, 40, "content");
    a.sync_ok();
    let snapshot = rig.server.snapshot();
    numbered(&a, 40, "newer");
    a.sync_ok();
    rig.server.restore(snapshot);
    let change = needs_confirm(&a.sync());
    let working = fail(&mut a, "f007.md", Failure::Permission);
    let report = a.engine().revert(&change.token).expect("undo");
    let reason = ProblemKind::Server(Failure::Permission);
    assert!(has_problem(&report, "f007.md", &reason), "{report:?}");
    assert!(a.engine().undo_waits().expect("undo"));
    repair(&mut a, working);
    a.sync_ok();
    assert_eq!(a.read("f007.md").as_deref(), Some("newer 7"));
    assert_eq!(rig.share(), a.files());
}

/// What a folder of the share holds is told without registering it.
pub fn share_is_counted_without_registering(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.write("one.md", "1");
    a.write("d/two.md", "22");
    a.sync_ok();
    let remote = rig.remote();
    let registered = remote.folders().expect("folders");
    let folder = registered
        .iter()
        .find(|f| f.id == rig.folder)
        .expect("the folder");
    let summary = remote.share_summary(&folder.path).expect("summary");
    assert!(summary.exists);
    assert_eq!((summary.files, summary.bytes), (2, 3));
    let registered = summary.folder.map(|f| f.id);
    assert_eq!(registered.as_deref(), Some(rig.folder.as_str()));
    let other = format!("{}-not-there", folder.path);
    let summary = remote.share_summary(&other).expect("summary");
    assert_eq!(summary, ShareSummary::default());
    let folders = remote.folders().expect("folders");
    assert!(folders.iter().all(|f| f.path != other));
    assert!(remote.share_summary("../outside").is_err());
}

/// What adding a folder would meet is told path by path.
pub fn preview_tells_the_differences(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    a.write("same.md", "same");
    a.write("differs.md", "shared");
    a.write("share_only.md", "x");
    a.sync_ok();
    let root = rig.scratch("new");
    for (name, content) in [
        ("same.md", "same"),
        ("differs.md", "mine"),
        ("local_only.md", "y"),
    ] {
        fs::write(root.join(name), content).expect("write");
    }
    let state = rig.scratch("state").join("preview.db");
    let config = EngineConfig::new(&rig.folder, &root, state, "p");
    let found = preview(&config, rig.server.remote("p").as_ref()).expect("preview");
    assert_eq!(found.different, 1);
    assert_eq!(found.different_paths, ["differs.md"]);
    assert_eq!((found.local_only, found.remote_only), (1, 1));
}

/// A difference of the execute permission alone is no conflict.
pub fn permission_alone_makes_no_conflict(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("p.md", "v1");
    a.sync_ok();
    b.sync_ok();
    let remote = rig.remote();
    let version = || rig.entries()["p.md"].version.clone();
    // as when only the permission of the file changes on the share
    let put = |base: String, text: &str| {
        let request = CommitRequest {
            device: "other".into(),
            ops: vec![Op::Put {
                path: "p.md".into(),
                base: Some(base),
                content: NewContent {
                    hash: hash::hash_bytes(text.as_bytes()),
                    size: text.len() as u64,
                    executable: true,
                    modified_ms: 1,
                    edit_age_ms: None,
                },
            }],
            allow_mass_change: false,
        };
        let mut response = remote.commit(&rig.folder, &request).expect("commit");
        response.results.remove(0)
    };
    let result = put(version(), "v1");
    assert!(matches!(result, OpResult::Applied { .. }), "{result:?}");

    // the content changed here, only the permission there
    let shown = version();
    b.write("p.md", "v2 from b");
    assert_eq!(b.sync_ok().new_conflicts, 0);
    assert_eq!(b.read("p.md").as_deref(), Some("v2 from b"));
    assert_eq!(rig.share(), map(&[("p.md", "v2 from b")]));

    // only the permission here, the content there
    let result = put(shown, "v1");
    assert!(matches!(result, OpResult::Superseded { .. }), "{result:?}");
    assert_eq!(rig.share(), map(&[("p.md", "v2 from b")]));
    assert!(rig.conflicts().is_empty());

    // the permission is the owner's: not the group's, which an ACL uses as a mask
    #[cfg(unix)]
    {
        let executable = || {
            let entry = rig.entries().remove("run.sh").expect("the file");
            entry.content.expect("content").executable
        };
        a.sync_ok();
        a.write("run.sh", "echo");
        set_mode(&a.path("run.sh"), 0o654);
        a.sync_ok();
        assert!(!executable());
        set_mode(&a.path("run.sh"), 0o744);
        a.sync_ok();
        assert!(executable());
    }
}

/// Every version of a path is reached, a page at a time.
pub fn versions_come_in_pages(server: Server) {
    let rig = Rig::new(server);
    let mut a = rig.device("a");
    for i in 0..25 {
        a.write("n.md", &format!("version {i}"));
        a.sync_ok();
    }
    let remote = rig.remote();
    let all = remote.versions(&rig.folder, "n.md").expect("versions");
    assert_eq!(all.len(), 25);
    let mut paged = Vec::new();
    let mut before: Option<String> = None;
    loop {
        let page = remote
            .versions_page(&rig.folder, "n.md", before.as_deref())
            .expect("page");
        assert!(!page.versions.is_empty());
        paged.extend(page.versions);
        assert!(paged.len() <= all.len());
        match page.next {
            Some(next) => before = Some(next),
            None => break,
        }
    }
    assert_eq!(paged, all);
}

/// Receiving a new content keeps who can read the file.
pub fn permissions_are_kept(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    a.write("private.md", "v1");
    a.sync_ok();
    b.sync_ok();
    #[cfg(unix)]
    set_mode(&b.path("private.md"), 0o600);
    a.write("private.md", "v2");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.read("private.md").as_deref(), Some("v2"));
    #[cfg(unix)]
    assert_eq!(mode(&b.path("private.md")), 0o600);
}

/// Storage which keeps no execute permission (Android's) sends no change of it, and a new content
/// from there keeps it.
pub fn a_storage_without_permissions_sends_none(server: Server) {
    let rig = Rig::new(server);
    let (mut a, mut b) = pair(&rig);
    b.permissions = false;
    b.reopen();
    a.write("run.sh", "v1");
    #[cfg(unix)]
    set_mode(&a.path("run.sh"), 0o755);
    a.sync_ok();
    b.sync_ok();
    // such storage does not show what was set
    #[cfg(unix)]
    set_mode(&b.path("run.sh"), 0o644);
    assert_eq!(b.sync_ok().uploaded, 0);
    b.write("run.sh", "v2");
    assert_eq!(b.sync_ok().uploaded, 1);
    a.sync_ok();
    assert_eq!(a.read("run.sh").as_deref(), Some("v2"));
    #[cfg(unix)]
    assert_ne!(mode(&a.path("run.sh")) & 0o100, 0);
}
