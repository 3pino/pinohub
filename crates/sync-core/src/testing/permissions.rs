//! Scenarios of permissions, among [`super::scenarios`]. On a system without permissions they do
//! nothing.

use std::sync::Arc;

use super::TestServer;

type Server = Arc<dyn TestServer>;

#[cfg(not(unix))]
mod elsewhere {
    use super::Server;

    pub fn the_execute_permission_is_not_lost(_: Server) {}
    pub fn permissions_are_synchronised(_: Server) {}
    pub fn permissions_of_two_devices_are_merged(_: Server) {}
    pub fn permissions_converge(_: Server) {}
    pub fn nothing_changes_right_after_an_update(_: Server) {}
    pub fn a_storage_without_permissions_sends_nothing_again(_: Server) {}
    pub fn versions_without_permissions_lose_no_content(_: Server) {}
    pub fn a_server_without_permissions_is_not_sent_to_again(_: Server) {}
}

#[cfg(not(unix))]
pub use elsewhere::*;
#[cfg(unix)]
pub use unix::*;

#[cfg(unix)]
mod unix {
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::Arc;

    use pinohub_sync_protocol::api::RestoreRequest;
    use pinohub_sync_protocol::{ConflictPolicy, Content, FolderSettings};

    use super::Server;
    use crate::remote::Remote;
    use crate::testing::{
        converge, on_a_storage_without_permissions, on_a_storage_without_shared_write, Device, Rig,
        Wrapped,
    };
    use crate::{Status, SyncReport};

    fn set_mode(device: &Device, path: &str, mode: u32) {
        fs::set_permissions(device.path(path), fs::Permissions::from_mode(mode))
            .expect("permissions");
    }

    fn mode_at(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    fn mode(device: &Device, path: &str) -> u32 {
        mode_at(&device.path(path))
    }

    fn write(device: &Device, path: &str, content: &str, mode: u32) {
        if device.exists(path) {
            set_mode(device, path, 0o600);
        }
        device.write(path, content);
        set_mode(device, path, mode);
    }

    fn on_server(rig: &Rig, path: &str) -> Content {
        rig.entries()[path].content.clone().expect("a file")
    }

    /// Nothing was sent or received.
    fn quiet(report: SyncReport) {
        assert_eq!(report.status, Status::UpToDate, "{report:?}");
        assert!(!report.changed(), "{report:?}");
    }

    /// `pair`: "a" and "b", which have `path` with `content` and `mode`.
    fn shared(rig: &Rig, path: &str, content: &str, mode_of_both: u32) -> (Device, Device) {
        let (mut a, mut b) = (rig.device("a"), rig.device("b"));
        write(&a, path, content, mode_of_both);
        a.sync_ok();
        b.sync_ok();
        assert_eq!(mode(&b, path), mode_of_both);
        (a, b)
    }

    /// Sends no more of permissions than an app of before them. Returns the connection for
    /// [`update`].
    fn before_permissions(device: &mut Device) -> Arc<dyn Remote> {
        let mut old = Wrapped::new(device.remote.clone());
        old.strip_modes = true;
        let working = std::mem::replace(&mut device.remote, Arc::new(old));
        device.reopen();
        working
    }

    fn update(device: &mut Device, working: Arc<dyn Remote>) {
        device.remote = working;
        device.reopen();
    }

    pub fn the_execute_permission_is_not_lost(server: Server) {
        let rig = Rig::new(server);
        let (mut a, mut b) = shared(&rig, "one.sh", "v1", 0o644);
        write(&a, "two.sh", "v1", 0o644);
        a.sync_ok();
        b.sync_ok();

        // the content on one side, the permission on the other: whoever is first
        a.write("one.sh", "v2");
        set_mode(&b, "one.sh", 0o755);
        a.sync_ok();
        b.sync();
        b.sync_ok();
        a.sync_ok();
        a.write("two.sh", "v2");
        set_mode(&b, "two.sh", 0o755);
        b.sync_ok();
        a.sync_ok();
        b.sync_ok();
        for path in ["one.sh", "two.sh"] {
            for device in [&a, &b] {
                assert_eq!(device.read(path).as_deref(), Some("v2"), "{path}");
                assert_eq!(mode(device, path), 0o755, "{path} of {}", device.name);
            }
            assert!(on_server(&rig, path).executable, "{path}");
        }

        // joining with the same content: what either side can execute stays so
        write(&a, "plain.sh", "p", 0o644);
        let working = before_permissions(&mut a);
        write(&a, "old.sh", "o", 0o644);
        a.sync_ok();
        update(&mut a, working);
        assert_eq!(on_server(&rig, "old.sh").mode, None);
        let mut c = rig.device("c");
        write(&c, "one.sh", "v2", 0o644);
        write(&c, "plain.sh", "p", 0o755);
        write(&c, "old.sh", "o", 0o755);
        c.sync_ok();
        a.sync_ok();
        for path in ["one.sh", "plain.sh", "old.sh"] {
            for device in [&a, &c] {
                assert_eq!(mode(device, path), 0o755, "{path} of {}", device.name);
            }
            assert!(on_server(&rig, path).executable, "{path}");
        }

        // a device without permissions renames, moves and edits
        let mut w = rig.device("w");
        w.permissions = false;
        w.reopen();
        w.sync_ok();
        w.rename("one.sh", "moved/one.sh");
        w.rename("plain.sh", "renamed.sh");
        w.write("two.sh", "v3 from w");
        w.sync_ok();
        a.sync_ok();
        for path in ["moved/one.sh", "renamed.sh", "two.sh"] {
            assert_eq!(mode(&a, path), 0o755, "{path}");
            assert!(on_server(&rig, path).executable, "{path}");
        }
        assert_eq!(a.read("two.sh").as_deref(), Some("v3 from w"));

        // written over in the share
        rig.server
            .share_write(&rig.folder, "two.sh", b"from the share");
        a.sync_ok();
        assert_eq!(a.read("two.sh").as_deref(), Some("from the share"));
        assert_eq!(mode(&a, "two.sh"), 0o755);
        assert!(rig.conflicts().is_empty());
        b.sync_ok();
        converge(&rig, &mut [&mut a, &mut b, &mut c, &mut w]);
        for path in ["moved/one.sh", "renamed.sh", "two.sh", "old.sh"] {
            assert_eq!(mode(&b, path), 0o755, "{path}");
        }
    }

    pub fn permissions_are_synchronised(server: Server) {
        let rig = Rig::new(server);
        let (mut a, mut b) = (rig.device("a"), rig.device("b"));
        let files = [
            ("private", 0o600),
            ("read-only", 0o444),
            ("run", 0o755),
            ("shared", 0o666),
            ("all", 0o777),
            ("plain", 0o644),
        ];
        for (name, mode) in files {
            write(&a, name, name, mode);
        }
        a.sync_ok();
        b.sync_ok();
        for (name, expected) in files {
            assert_eq!(mode(&b, name), expected, "{name}");
            assert_eq!(on_server(&rig, name).mode, Some(expected), "{name}");
        }
        quiet(a.sync_ok());
        quiet(b.sync_ok());

        // the permissions alone, either way
        set_mode(&a, "plain", 0o600);
        a.sync_ok();
        b.sync_ok();
        assert_eq!(mode(&b, "plain"), 0o600);
        set_mode(&b, "plain", 0o640);
        b.sync_ok();
        a.sync_ok();
        assert_eq!(mode(&a, "plain"), 0o640);
        quiet(b.sync_ok());

        // new content of a file which cannot be written arrives
        write(&a, "read-only", "new", 0o444);
        a.sync_ok();
        b.sync_ok();
        assert_eq!(b.read("read-only").as_deref(), Some("new"));
        assert_eq!(mode(&b, "read-only"), 0o444);

        // an earlier version comes back with its permissions
        let remote = rig.remote();
        let first = remote
            .versions(&rig.folder, "plain")
            .expect("versions")
            .pop()
            .expect("the first");
        remote
            .restore(
                &rig.folder,
                &RestoreRequest {
                    path: "plain".into(),
                    version: first.version,
                    current_version: Some(rig.entries()["plain"].version.clone()),
                },
            )
            .expect("restore");
        a.sync_ok();
        b.sync_ok();
        assert_eq!((mode(&a, "plain"), mode(&b, "plain")), (0o644, 0o644));

        // a lost record loses nothing of it
        b.lose_state();
        quiet(b.sync_ok());
        for (name, _) in files {
            assert_eq!(mode(&b, name), mode(&a, name), "{name}");
        }
        assert!(rig.conflicts().is_empty());

        // one which nobody can read is not sent; root can
        set_mode(&a, "private", 0o000);
        if fs::File::open(a.path("private")).is_err() {
            let report = a.sync();
            assert_eq!(report.uploaded, 0, "{report:?}");
            assert_eq!(on_server(&rig, "private").mode, Some(0o600));
        }
        set_mode(&a, "private", 0o600);
        a.sync_ok();
    }

    pub fn permissions_of_two_devices_are_merged(server: Server) {
        let rig = Rig::new(server);
        let (mut a, mut b) = shared(&rig, "f", "v1", 0o644);
        let both = |a: &Device, b: &Device, content: &str, expected: u32| {
            for device in [a, b] {
                assert_eq!(device.read("f").as_deref(), Some(content));
                assert_eq!(mode(device, "f"), expected, "{}", device.name);
            }
        };

        // other bits on each side
        set_mode(&a, "f", 0o664);
        set_mode(&b, "f", 0o640);
        a.sync_ok();
        b.sync_ok();
        a.sync_ok();
        both(&a, &b, "v1", 0o660);

        // the content on one side, the permissions on the other
        a.write("f", "v2");
        set_mode(&b, "f", 0o600);
        a.sync_ok();
        b.sync();
        b.sync_ok();
        a.sync_ok();
        both(&a, &b, "v2", 0o600);
        set_mode(&b, "f", 0o640);
        a.write("f", "v3");
        b.sync_ok();
        a.sync_ok();
        b.sync_ok();
        both(&a, &b, "v3", 0o640);
        assert!(rig.conflicts().is_empty());

        // both contents: a conflict of the contents only
        a.write("f", "from a");
        b.write("f", "from b");
        set_mode(&b, "f", 0o600);
        a.sync_ok();
        assert_eq!(b.sync().new_conflicts, 1);
        b.sync_ok();
        a.sync_ok();
        both(&a, &b, "from a", 0o600);
        assert_eq!(rig.conflicts().len(), 1);
        assert!(rig.server_has("from b"));
    }

    /// The shape of a folder which was copied from a drive without permissions, and which each
    /// device has under its own umask.
    fn mixed(number: usize) -> u32 {
        match number % 40 {
            0 => 0o777,
            1..=10 => 0o666,
            11 => 0o755,
            12..=25 => 0o664,
            26 => 0o600,
            27 => 0o444,
            _ => 0o644,
        }
    }

    pub fn nothing_changes_right_after_an_update(server: Server) {
        const FILES: usize = 3000;
        let rig = Rig::new(server);
        let (mut a, mut b) = (rig.device("a"), rig.device("b"));
        let connections = [before_permissions(&mut a), before_permissions(&mut b)];
        let name = |n: usize| format!("{}/{n}.md", n % 30);
        for n in 0..FILES {
            write(&a, &name(n), &format!("{n}"), mixed(n));
        }
        a.sync_ok();
        b.sync_ok();
        // other permissions than the other device's, but for the execute permission
        for n in (0..FILES).step_by(7) {
            let executes = mode(&b, &name(n)) & 0o100;
            set_mode(&b, &name(n), 0o640 | executes);
        }
        b.sync_ok();
        a.sync_ok();
        for (device, working) in [&mut a, &mut b].into_iter().zip(connections) {
            // what is recorded of permissions by an app of before them
            device.forget_modes();
            update(device, working);
        }

        let modes = |device: &Device| -> Vec<u32> {
            (0..FILES).map(|n| mode(device, &name(n))).collect()
        };
        let (entries, of_a, of_b) = (rig.entries(), modes(&a), modes(&b));
        assert!(of_a != of_b, "the two differ");
        assert!(entries
            .values()
            .filter_map(|e| e.content.as_ref())
            .all(|c| c.mode.is_none()));
        for _ in 0..2 {
            quiet(a.sync_ok());
            quiet(b.sync_ok());
        }
        assert!(rig.entries() == entries, "nothing was written to the server");
        assert!(modes(&a) == of_a && modes(&b) == of_b, "no file was changed");

        // what is changed from now on is synchronised, and nothing else with it
        set_mode(&a, &name(1), 0o600);
        let report = a.sync_ok();
        assert_eq!(report.uploaded, 1, "{report:?}");
        b.sync_ok();
        assert_eq!(mode(&b, &name(1)), 0o600);
        let changed = rig.entries();
        let differing = changed.iter().filter(|(p, e)| entries.get(*p) != Some(e));
        assert_eq!(differing.count(), 1);
        assert_eq!(modes(&b).iter().zip(&of_b).filter(|(x, y)| x != y).count(), 1);
        quiet(a.sync_ok());
        quiet(b.sync_ok());
    }

    pub fn a_storage_without_permissions_sends_nothing_again(server: Server) {
        let rig = Rig::new(server);
        let (mut a, mut fat) = (rig.device("a"), rig.device("fat"));
        let files = [
            ("private", 0o600),
            ("shared", 0o666),
            ("run", 0o755),
            ("plain", 0o644),
        ];
        for (name, mode) in files {
            write(&a, name, name, mode);
        }
        a.sync_ok();
        let unchanged = |rig: &Rig, device: &mut Device| {
            let before = rig.entries();
            for _ in 0..3 {
                quiet(device.sync_ok());
            }
            assert!(rig.entries() == before, "{}", device.name);
        };
        let permissions_stay = |rig: &Rig| {
            for (name, mode) in files {
                assert_eq!(on_server(rig, name).mode, Some(mode), "{name}");
            }
        };

        {
            let _storage = on_a_storage_without_permissions();
            fat.sync_ok();
            unchanged(&rig, &mut fat);
            fat.write("private", "edited without permissions");
            fat.write("shared", "edited there too");
            fat.sync_ok();
            unchanged(&rig, &mut fat);
        }
        permissions_stay(&rig);
        a.sync_ok();
        assert_eq!(a.read("private").as_deref(), Some("edited without permissions"));
        assert_eq!((mode(&a, "private"), mode(&a, "shared")), (0o600, 0o666));

        // one which is tried and found to keep permissions, but not all of them
        let mut limited = rig.device("limited");
        {
            let _storage = on_a_storage_without_shared_write();
            limited.sync_ok();
            assert_eq!(mode(&limited, "shared"), 0o644);
            unchanged(&rig, &mut limited);
            limited.write("shared", "edited on a limited one");
            limited.sync_ok();
            unchanged(&rig, &mut limited);
        }
        a.sync_ok();
        write(&a, "shared", "and here again", 0o666);
        a.sync_ok();
        {
            let _storage = on_a_storage_without_shared_write();
            limited.sync_ok();
            unchanged(&rig, &mut limited);
            assert_eq!(limited.read("shared").as_deref(), Some("and here again"));
        }
        permissions_stay(&rig);
        a.sync_ok();
        assert_eq!(mode(&a, "shared"), 0o666);
        assert!(rig.conflicts().is_empty());
    }

    /// `old` sends no permissions, as an app of before them.
    pub fn versions_without_permissions_lose_no_content(server: Server) {
        let rig = Rig::new(server);
        let (mut new, mut old) = (rig.device("new"), rig.device("old"));
        before_permissions(&mut old);
        write(&new, "f", "v1", 0o600);
        new.sync_ok();
        old.sync_ok();

        // the server keeps what an old app says nothing of
        old.write("f", "from old");
        old.sync_ok();
        new.sync_ok();
        assert_eq!(new.read("f").as_deref(), Some("from old"));
        assert_eq!(mode(&new, "f"), 0o600);
        assert_eq!(on_server(&rig, "f").mode, Some(0o600));

        // permissions here and content there, either first
        set_mode(&new, "f", 0o640);
        old.write("f", "from old again");
        new.sync_ok();
        old.sync();
        old.sync_ok();
        new.sync_ok();
        old.write("f", "and again");
        set_mode(&new, "f", 0o660);
        old.sync_ok();
        new.sync();
        new.sync_ok();
        old.sync_ok();
        for device in [&new, &old] {
            assert_eq!(device.read("f").as_deref(), Some("and again"));
        }
        assert_eq!(mode(&new, "f"), 0o660);
        assert_eq!(on_server(&rig, "f").mode, Some(0o660));
        assert!(rig.conflicts().is_empty());

        // both edit: both contents stay, whoever is first
        for (round, first) in ["old", "new"].into_iter().enumerate() {
            old.write("f", &format!("old {round}"));
            new.write("f", &format!("new {round}"));
            set_mode(&new, "f", 0o600);
            let mut order = [&mut old, &mut new];
            if first == "new" {
                order.reverse();
            }
            for device in order {
                device.sync();
            }
            converge(&rig, &mut [&mut new, &mut old]);
            for content in [format!("old {round}"), format!("new {round}")] {
                assert!(rig.server_has(&content), "{content}");
            }
        }

        // an old app renames: the file is new to the server, and its content stays
        old.rename("f", "g");
        old.sync_ok();
        new.sync_ok();
        assert_eq!(new.read("g"), old.read("g"));
        assert!(!new.exists("f"));
        converge(&rig, &mut [&mut new, &mut old]);
    }

    /// As against a server of before permissions, which records none: every device's are stripped
    /// on the way.
    pub fn a_server_without_permissions_is_not_sent_to_again(server: Server) {
        let rig = Rig::new(server);
        let (mut a, mut b) = (rig.device("a"), rig.device("b"));
        before_permissions(&mut a);
        before_permissions(&mut b);
        write(&a, "private", "v1", 0o600);
        write(&a, "run", "v1", 0o755);
        a.sync_ok();
        b.sync_ok();
        assert_eq!(mode(&b, "run") & 0o100, 0o100);
        quiet(a.sync_ok());
        quiet(b.sync_ok());

        // the r and w stay where they were set, and are sent once
        set_mode(&a, "private", 0o640);
        a.sync_ok();
        b.sync_ok();
        for _ in 0..2 {
            quiet(a.sync_ok());
            quiet(b.sync_ok());
        }
        assert_eq!(mode(&a, "private"), 0o640);
        assert_eq!(b.read("private").as_deref(), Some("v1"));

        // the execute permission and the contents go as before
        set_mode(&a, "private", 0o750);
        b.write("run", "v2");
        a.sync_ok();
        b.sync_ok();
        a.sync_ok();
        quiet(a.sync_ok());
        quiet(b.sync_ok());
        for device in [&a, &b] {
            assert_eq!(device.read("run").as_deref(), Some("v2"));
            assert_eq!(mode(device, "run") & 0o100, 0o100);
            assert_eq!(mode(device, "private") & 0o100, 0o100);
        }
        assert!(rig.conflicts().is_empty());
    }

    /// SplitMix64: the same numbers everywhere.
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % n as u64) as usize
        }
    }

    /// Writes, changes of permissions, deletions and renames on two devices: in the end both have
    /// the same files with the same permissions, as the server says.
    pub fn permissions_converge(server: Server) {
        const FILES: [&str; 5] = ["a.md", "b.sh", "c", "d/e", "d/f.sh"];
        const MODES: [u32; 10] = [
            0o400, 0o444, 0o600, 0o640, 0o644, 0o664, 0o666, 0o700, 0o755, 0o777,
        ];
        for seed in [1, 2, 3] {
            let settings = FolderSettings {
                conflict: ConflictPolicy::Latest,
                ..FolderSettings::default()
            };
            let rig = Rig::with(server.clone(), settings);
            let mut devices = [rig.device("a"), rig.device("b")];
            let mut random = Random(seed);
            for number in 0..300 {
                let device = &mut devices[random.below(2)];
                let path = FILES[random.below(FILES.len())];
                // captured by the test harness, and shown when the test fails
                println!("seed {seed}, operation {number}: {} {path}", device.name);
                match random.below(20) {
                    0..=4 => {
                        let kept = device.exists(path).then(|| mode(device, path));
                        let content = format!("content {}", random.below(50));
                        write(device, path, &content, kept.unwrap_or(0o644));
                        println!("  write {content}");
                    }
                    5..=9 if device.exists(path) => {
                        let wanted = MODES[random.below(MODES.len())];
                        set_mode(device, path, wanted);
                        println!("  chmod {wanted:o}");
                    }
                    10 if device.exists(path) => {
                        device.remove(path);
                        println!("  delete");
                    }
                    11 if device.exists(path) => {
                        let to = FILES[random.below(FILES.len())];
                        device.rename(path, to);
                        println!("  rename to {to}");
                    }
                    _ => {
                        let report = device.sync();
                        println!("  sync: {report:?}");
                        if let Status::NeedsConfirm(change) = &report.status {
                            device.engine().approve(&change.token).expect("approve");
                        }
                    }
                }
            }
            let [a, b] = &mut devices;
            converge(&rig, &mut [a, b]);
            // what only changes permissions does not count as a change above
            for _ in 0..3 {
                a.sync_ok();
                b.sync_ok();
            }
            let modes = |device: &Device| -> BTreeMap<String, u32> {
                let paths = device.files().into_keys();
                paths
                    .map(|path| (path.clone(), mode(device, &path)))
                    .collect()
            };
            assert_eq!(modes(a), modes(b), "seed {seed}");
            for (path, mode) in modes(a) {
                assert_eq!(on_server(&rig, &path).mode, Some(mode), "seed {seed}: {path}");
            }
            quiet(a.sync_ok());
            quiet(b.sync_ok());
        }
    }
}
