//! Random operations by two devices and over the share, with cycles which stop half way or during
//! which files change, restarts and lost state.
//!
//! After every cycle: content which the device had when the cycle began is still a current file, a
//! version or a conflict. Whenever the engine takes content away from a path, the server has it.
//! When the operations end, both devices and the share become the same.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pinohub_sync_protocol::api::{Choice, UpdateFolder};
use pinohub_sync_protocol::path::{self as names, MARKER_DIR};
use pinohub_sync_protocol::{hash, ConflictPolicy, FolderSettings};

use super::{contents_of, converge, tree, Device, Rig, TestServer};
use crate::fsutil::join_rel;
use crate::{Remote, Status, Step};

const OPERATIONS: u32 = 1000;
/// Another seed is tried with `PINOHUB_SYNC_SEED`.
const SEED: u64 = 20261226;

/// What the operations write, delete and rename. `d` and `x` are also folders.
const FILES: &[&str] = &[
    "a.md",
    "b.md",
    "c.md",
    "d",
    "d/e.md",
    "d/f.md",
    "d/g/h.md",
    "x",
    "x/y.md",
    "n o/日記.md",
    ".obsidian/app.json",
];
const FOLDERS: &[&str] = &["d", "d/g", "x", "n o", "empty"];
/// Excluded by default; only ever written by a device.
const EXCLUDED: &str = "scratch.tmp";

/// SplitMix64: the same numbers everywhere.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick(&mut self, from: &[&'static str]) -> &'static str {
        from[self.below(from.len())]
    }
}

#[derive(Debug, Clone, Copy)]
enum Change {
    Write(&'static str, u64),
    Delete(&'static str),
    Rename(&'static str, &'static str),
    Mkdir(&'static str),
    /// Everything at once.
    Clear,
}

fn random_change(random: &mut Random) -> Change {
    match random.below(40) {
        0..=18 => Change::Write(random.pick(FILES), random.next()),
        19 => Change::Write(EXCLUDED, random.next()),
        20..=27 => Change::Delete(random.pick(FILES)),
        28..=29 => Change::Delete(random.pick(FOLDERS)),
        30..=34 => Change::Rename(random.pick(FILES), random.pick(FILES)),
        35..=36 => Change::Rename(random.pick(FOLDERS), random.pick(FOLDERS)),
        37..=38 => Change::Mkdir(random.pick(FOLDERS)),
        _ => Change::Clear,
    }
}

/// Mostly different contents, sometimes empty or one which other files have too.
fn content(number: u64) -> String {
    match number % 12 {
        0 => String::new(),
        1 => "the same text".into(),
        _ => format!("content {number}"),
    }
}

fn remove(path: &Path) {
    let _ = if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
}

fn no_file_above(root: &Path, path: &str) -> bool {
    names::ancestors(path).all(|dir| !join_rel(root, dir).is_file())
}

/// What a person or a program does to a device's folder.
fn apply(root: &Path, change: Change) {
    match change {
        Change::Write(path, number) => {
            for dir in names::ancestors(path) {
                let dir = join_rel(root, dir);
                if dir.is_file() {
                    remove(&dir);
                }
            }
            let file = join_rel(root, path);
            if file.is_dir() {
                remove(&file);
            }
            fs::create_dir_all(file.parent().expect("parent")).expect("folders");
            fs::write(file, content(number)).expect("write");
        }
        Change::Delete(path) => remove(&join_rel(root, path)),
        Change::Rename(from, to) => {
            let (source, target) = (join_rel(root, from), join_rel(root, to));
            let possible = from != to
                && !names::is_under(to, from)
                && source.exists()
                && !target.exists()
                && no_file_above(root, to);
            if possible {
                fs::create_dir_all(target.parent().expect("parent")).expect("folders");
                fs::rename(source, target).expect("rename");
            }
        }
        Change::Mkdir(path) => {
            if no_file_above(root, path) {
                let _ = fs::create_dir_all(join_rel(root, path));
            }
        }
        Change::Clear => {
            for entry in fs::read_dir(root).expect("folder").flatten() {
                if entry.file_name() != std::ffi::OsStr::new(MARKER_DIR) {
                    remove(&entry.path());
                }
            }
        }
    }
}

/// The files of a folder and the hashes of their contents.
fn files(root: &Path) -> BTreeMap<String, String> {
    tree(root)
        .0
        .into_iter()
        .map(|(path, c)| (path, hash::hash_bytes(c.as_bytes())))
        .collect()
}

fn held(root: &Path) -> BTreeSet<String> {
    files(root).into_values().collect()
}

#[derive(Clone)]
struct World {
    remote: Arc<dyn Remote>,
    folder: String,
    roots: [PathBuf; 2],
}

impl World {
    fn on_server(&self) -> BTreeSet<String> {
        contents_of(self.remote.as_ref(), &self.folder)
    }

    fn on_devices(&self) -> BTreeSet<String> {
        self.roots.iter().flat_map(|root| held(root)).collect()
    }

    /// Whether the server has a content which was last seen at `path`.
    fn server_has(&self, path: &str, content: &str) -> bool {
        let versions = self.remote.versions(&self.folder, path).expect("versions");
        versions
            .iter()
            .any(|v| v.content.as_ref().is_some_and(|c| c.hash == content))
            // in a conflict, or under another path
            || self.on_server().contains(content)
    }
}

/// The end of a cycle which is stopped on purpose.
struct Interrupted;

/// What happens at one of a cycle's steps.
#[derive(Debug, Clone, Copy)]
enum Disturbance {
    None,
    Stop,
    Change(Change),
}

/// Runs `work` on a device and checks that nothing which it could have read is lost.
fn checked(
    world: &World,
    device: &mut Device,
    disturbance: Disturbance,
    at: usize,
    work: impl FnOnce(&mut Device) -> Option<Status>,
) -> Option<Status> {
    let before = files(&device.root);
    // what the disturbance itself took away, before the engine may have read it
    let destroyed = Arc::new(Mutex::new(BTreeSet::<String>::new()));
    let unsafe_removals = Arc::new(Mutex::new(Vec::<String>::new()));
    {
        let world = world.clone();
        let root = device.root.clone();
        let destroyed = destroyed.clone();
        let unsafe_removals = unsafe_removals.clone();
        let steps = AtomicUsize::new(0);
        device.observe(move |step| {
            if let Step::Removed { path, hash } = step {
                if !world.server_has(path, hash) {
                    unsafe_removals.lock().expect("lock").push(path.to_owned());
                }
            }
            if steps.fetch_add(1, Ordering::SeqCst) + 1 != at {
                return;
            }
            match disturbance {
                Disturbance::None => {}
                Disturbance::Stop => resume_unwind(Box::new(Interrupted)),
                Disturbance::Change(change) => {
                    let had = held(&root);
                    apply(&root, change);
                    let has = held(&root);
                    destroyed
                        .lock()
                        .expect("lock")
                        .extend(had.difference(&has).cloned());
                }
            }
        });
    }
    let status = match catch_unwind(AssertUnwindSafe(|| work(&mut *device))) {
        Ok(status) => status,
        Err(payload) if payload.is::<Interrupted>() => {
            device.reopen();
            None
        }
        Err(payload) => resume_unwind(payload),
    };
    device.observe(|_| {});

    let unsafe_removals = unsafe_removals.lock().expect("lock").clone();
    assert!(
        unsafe_removals.is_empty(),
        "{}: taken away while the server did not have them: {unsafe_removals:?}",
        device.name
    );
    let destroyed = destroyed.lock().expect("lock").clone();
    let on_devices = world.on_devices();
    for (path, content) in &before {
        assert!(
            destroyed.contains(content)
                || on_devices.contains(content)
                || world.server_has(path, content),
            "{}: the content of {path} is gone ({content})",
            device.name
        );
    }
    status
}

fn cycle(world: &World, device: &mut Device, random: &mut Random) {
    let disturbance = match random.below(10) {
        0 => Disturbance::Stop,
        1..=3 => Disturbance::Change(random_change(random)),
        _ => Disturbance::None,
    };
    let at = 1 + random.below(30);
    let status = checked(world, device, disturbance, at, |device| {
        Some(device.sync().status)
    });
    let Some(Status::NeedsConfirm(change)) = status else {
        return;
    };
    match random.below(3) {
        0 => device.engine().approve(&change.token).expect("approve"),
        1 => {
            checked(world, device, Disturbance::None, 0, |device| {
                let report = device.engine().revert(&change.token).expect("undo");
                Some(report.status)
            });
        }
        // it waits
        _ => {}
    }
}

/// Tells which seed failed.
struct Seed(u64);

impl Drop for Seed {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!(
                "the random test failed with PINOHUB_SYNC_SEED={} (operations are printed above)",
                self.0
            );
        }
    }
}

fn leftovers(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| {
            if e.path().is_dir() {
                leftovers(&e.path())
            } else {
                1
            }
        })
        .sum()
}

/// The seeds of an ordinary run besides [`SEED`]: each found a fault once.
const MORE_SEEDS: [u64; 4] = [48, 64, 165, 1551];

/// With `PINOHUB_SYNC_SEED` set, that seed only.
pub fn random_operations(server: Arc<dyn TestServer>) {
    let told = std::env::var("PINOHUB_SYNC_SEED")
        .ok()
        .and_then(|s| s.parse().ok());
    match told {
        Some(seed) => run(server, seed),
        None => {
            for seed in [SEED].into_iter().chain(MORE_SEEDS) {
                run(server.clone(), seed);
            }
        }
    }
}

fn run(server: Arc<dyn TestServer>, seed: u64) {
    let _told = Seed(seed);
    let mut random = Random(seed);
    let rig = Rig::new(server);
    let mut devices = [rig.device("a"), rig.device("b")];
    let world = World {
        remote: rig.remote(),
        folder: rig.folder.clone(),
        roots: [devices[0].root.clone(), devices[1].root.clone()],
    };
    let mut seen = BTreeSet::new();

    for number in 0..OPERATIONS {
        let who = random.below(2);
        let device = &mut devices[who];
        let kind = random.below(100);
        // captured by the test harness, and shown when the test fails
        println!("operation {number}: device {}, kind {kind}", device.name);
        match kind {
            0..=44 => {
                let change = random_change(&mut random);
                println!("  {change:?}");
                apply(&device.root, change);
            }
            45..=79 => cycle(&world, device, &mut random),
            80..=82 => {
                let path = random.pick(FILES);
                let text = content(random.next());
                rig.server.share_write(&rig.folder, path, text.as_bytes());
            }
            83..=84 => {
                let path = if random.below(2) == 0 {
                    random.pick(FILES)
                } else {
                    random.pick(FOLDERS)
                };
                rig.server.share_delete(&rig.folder, path);
            }
            85..=88 => {
                let open = world.remote.conflicts(&rig.folder).expect("conflicts");
                if !open.is_empty() {
                    let conflict = &open[random.below(open.len())];
                    let choice = [Choice::Current, Choice::Conflict, Choice::Both][random.below(3)];
                    let current = conflict.current.as_ref().map(|e| e.version.clone());
                    // refused when a folder is at the path meanwhile
                    let _ = device
                        .engine()
                        .resolve_conflict(&conflict.id, choice, current);
                }
            }
            89..=91 => device.reopen(),
            92 => device.lose_state(),
            93..=94 => {
                let conflict = if random.below(2) == 0 {
                    ConflictPolicy::Manual
                } else {
                    ConflictPolicy::Latest
                };
                let settings = FolderSettings {
                    conflict,
                    ..FolderSettings::default()
                };
                world
                    .remote
                    .update_folder(
                        &rig.folder,
                        &UpdateFolder {
                            settings,
                            base: None,
                        },
                    )
                    .expect("settings");
            }
            _ => {
                for device in &mut devices {
                    cycle(&world, device, &mut random);
                }
            }
        }
        // now and then: it reads the whole history
        if number % 100 == 99 {
            seen.extend(world.on_server());
        }
    }

    let [a, b] = &mut devices;
    converge(&rig, &mut [a, b]);
    let mut anywhere = world.on_server();
    anywhere.extend(world.on_devices());
    let gone: Vec<&String> = seen.difference(&anywhere).collect();
    assert!(
        gone.is_empty(),
        "contents the server no longer has: {gone:?}"
    );
    for device in &devices {
        for holder in ["aside", "renaming", "tmp"] {
            let left = leftovers(&device.root.join(MARKER_DIR).join(holder));
            assert_eq!(left, 0, "{}: files left in {holder}", device.name);
        }
    }
}
