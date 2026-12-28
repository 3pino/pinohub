//! 「アプリの設定」: the apps' common folder, of which only the settings and the drafts are synchronised.

use std::fs;

use pinohub_sync_core::testing::{Device, HttpMemoryServer, Rig};
use pinohub_sync_core::{Engine, JoinChoice, ProblemKind, Status};
use pinohub_sync_protocol::{ConflictPolicy, FolderSettings};

const FIXPLOR: &str = "fixplor/settings.jsonc";
const OFFSAVE: &str = "offsave/settings.jsonc";
const DISNANS: &str = "disnans/settings.jsonc";
const DRAFT: &str =
    "disnans/drafts/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json";

const A: &str = "// A\n{\"version\":1,\"places\":[{\"id\":\"a\"}]}\n";
const B: &str = "{\"version\":1,\"places\":[{\"id\":\"b\"}]}\n";

fn rig() -> Rig {
    Rig::new(HttpMemoryServer::start())
}

/// Each app has run in the version which this needs.
fn migrated(device: &Device) {
    for (app, ids) in [
        ("fixplor", "\"index-ignore\",\"settings\""),
        ("disnans", "\"settings\""),
    ] {
        device.write(
            &format!("{app}/local/migration-state.json"),
            &format!("{{\"schemaVersion\":1,\"migratedIds\":[{ids}]}}"),
        );
    }
}

fn device(rig: &Rig, name: &str) -> Device {
    let device = rig.app_settings_device(name);
    migrated(&device);
    device
}

#[test]
fn only_the_settings_and_the_drafts_leave_or_arrive() {
    let rig = rig();
    let mut a = device(&rig, "a");
    let secrets = [
        "fixplor/secrets/dav-creds.json",
        "fixplor/local/dav-pins.json",
        "fixplor/cache/dir-index.txt",
        "fixplor/logs/app.log",
        "fixplor/settings.jsonc.before-migration-1",
        "pinohub/settings.jsonc",
        "pinohub/secrets/tailscale.json",
        "kakiume/settings.jsonc",
        "kakiume/diag/keys.log",
        "offsave/secrets/token",
        "notes.md",
    ];
    for path in secrets {
        a.write(path, "{\"secret\":1}");
    }
    for path in [FIXPLOR, OFFSAVE, DISNANS, DRAFT] {
        a.write(path, A);
    }
    a.sync_ok();
    let mut expected = [DRAFT, DISNANS, FIXPLOR, OFFSAVE];
    expected.sort_unstable();
    assert_eq!(rig.share().keys().collect::<Vec<_>>(), expected);
    assert!(!rig.server_has("{\"secret\":1}"));

    // what another writer put into the folder of the server does not arrive
    let mut other = rig.device("other");
    other.sync_ok();
    other.write("fixplor/secrets/dav-creds.json", "theirs");
    other.write("kakiume/dict.db", "theirs");
    other.sync_ok();
    a.sync_ok();
    assert_eq!(
        a.read("fixplor/secrets/dav-creds.json").as_deref(),
        Some("{\"secret\":1}")
    );
    assert!(!a.exists("kakiume/dict.db"));
}

#[test]
fn a_second_device_takes_the_servers_and_its_own_stays_a_version() {
    let rig = rig();
    let mut a = device(&rig, "a");
    a.write(FIXPLOR, A);
    a.sync_ok();

    let mut b = device(&rig, "b");
    b.write(FIXPLOR, B);
    b.write(OFFSAVE, "{\"showHidden\":true}");
    b.engine()
        .set_join_choice(JoinChoice::Download)
        .expect("choose");
    b.sync_ok();
    b.sync_ok();
    assert_eq!(b.read(FIXPLOR).as_deref(), Some(A));
    assert!(rig.server_has(B), "what was replaced is kept");
    a.sync_ok();
    assert_eq!(a.read(FIXPLOR).as_deref(), Some(A));
    // what the first device did not have is added
    assert!(a.exists(OFFSAVE));

    // and changes go both ways from then on
    b.write(FIXPLOR, B);
    b.sync_ok();
    a.sync_ok();
    assert_eq!(a.read(FIXPLOR).as_deref(), Some(B));
}

#[test]
fn an_empty_or_broken_file_does_not_reach_the_others() {
    let rig = rig();
    let mut a = device(&rig, "a");
    let mut b = device(&rig, "b");
    a.write(FIXPLOR, A);
    a.sync_ok();
    b.sync_ok();

    for blank in ["", "  \n", "{}", "{\"version\":1}"] {
        b.write(FIXPLOR, blank);
        b.sync_ok();
        assert_eq!(b.read(FIXPLOR).as_deref(), Some(A), "{blank:?}");
        a.sync_ok();
        assert_eq!(a.read(FIXPLOR).as_deref(), Some(A), "{blank:?}");
    }

    let broken = "{\"version\":1,\"places\":[";
    b.write(FIXPLOR, broken);
    let report = b.sync();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.path == FIXPLOR && p.kind == ProblemKind::Unreadable),
        "{report:?}"
    );
    // it is left as it is, for the person who is writing it
    assert_eq!(b.read(FIXPLOR).as_deref(), Some(broken));
    assert_eq!(rig.share()[FIXPLOR], A);
    b.write(FIXPLOR, B);
    b.sync_ok();
    a.sync_ok();
    assert_eq!(a.read(FIXPLOR).as_deref(), Some(B));

    // a device which joins with such a file takes the server's
    let mut c = device(&rig, "c");
    c.write(FIXPLOR, "{}");
    c.sync_ok();
    assert_eq!(c.read(FIXPLOR).as_deref(), Some(B));
}

#[test]
fn a_file_without_a_setting_is_never_sent() {
    let rig = rig();
    let mut a = device(&rig, "a");
    a.write(FIXPLOR, "{\"version\":1}");
    a.write(DISNANS, "{\"schemaVersion\":1,\"server_url\":null}");
    a.sync_ok();
    assert!(rig.share().is_empty());
}

#[test]
fn an_app_of_an_older_version_is_left_alone() {
    let rig = rig();
    let mut a = device(&rig, "a");
    a.write(FIXPLOR, A);
    a.sync_ok();

    // Fixplor here has not run in the version which moved its index's list
    let mut b = rig.app_settings_device("b");
    b.write(
        "fixplor/local/migration-state.json",
        "{\"schemaVersion\":1,\"migratedIds\":[\"settings\"]}",
    );
    b.write(FIXPLOR, B);
    b.write(OFFSAVE, "{\"showHidden\":true}");
    b.sync_ok();
    assert_eq!(b.read(FIXPLOR).as_deref(), Some(B));
    assert_eq!(rig.share()[FIXPLOR], A);
    // an app which records none is synchronised
    assert!(rig.share().contains_key(OFFSAVE));

    // updated: its own is kept as a version and the server's arrives, after joining too
    migrated(&b);
    b.sync_ok();
    b.sync_ok();
    assert_eq!(b.read(FIXPLOR).as_deref(), Some(A));
    assert_eq!(rig.share()[FIXPLOR], A);
    assert!(rig.server_has(B));
}

#[test]
fn a_reset_app_takes_the_settings_of_the_others() {
    let rig = rig();
    let mut a = device(&rig, "a");
    let mut b = device(&rig, "b");
    a.write(FIXPLOR, A);
    a.sync_ok();
    b.sync_ok();

    // the app's folder is deleted on one device, and the app makes it again when it starts
    a.remove("fixplor");
    a.sync_ok();
    assert_eq!(rig.share()[FIXPLOR], A, "no deletion is sent");
    migrated(&a);
    a.write(FIXPLOR, B);
    a.sync_ok();
    a.sync_ok();
    b.sync_ok();
    assert_eq!(rig.share()[FIXPLOR], A);
    assert_eq!(a.read(FIXPLOR).as_deref(), Some(A));
    assert_eq!(b.read(FIXPLOR).as_deref(), Some(A));
    assert!(rig.server_has(B), "what it made is kept");
}

#[test]
fn a_deleted_settings_file_is_put_back_and_a_deleted_draft_is_not() {
    let rig = rig();
    let mut a = device(&rig, "a");
    let mut b = device(&rig, "b");
    for path in [FIXPLOR, OFFSAVE, DRAFT] {
        a.write(path, A);
    }
    a.sync_ok();
    b.sync_ok();

    a.remove(FIXPLOR);
    a.remove("offsave");
    a.remove(DRAFT);
    a.sync_ok();
    a.sync_ok();
    b.sync_ok();
    for path in [FIXPLOR, OFFSAVE] {
        assert_eq!(rig.share()[path], A, "{path}");
        assert_eq!(a.read(path).as_deref(), Some(A), "{path}");
        assert_eq!(b.read(path).as_deref(), Some(A), "{path}");
    }
    assert!(!rig.share().contains_key(DRAFT));
    assert!(!a.exists(DRAFT));
    assert!(!b.exists(DRAFT));
}

/// The server goes back to an earlier state: what is newer here is asked about before it is replaced, in a folder
/// as in the apps' settings.
#[test]
fn after_the_server_goes_back_nothing_of_the_settings_is_replaced_unasked() {
    for app_settings in [false, true] {
        for undo in [false, true] {
            let rig = Rig::with(
                HttpMemoryServer::start(),
                FolderSettings {
                    conflict: ConflictPolicy::Latest,
                    ..FolderSettings::default()
                },
            );
            let make = |name: &str| {
                if app_settings {
                    device(&rig, name)
                } else {
                    rig.device(name)
                }
            };
            let mut a = make("a");
            let mut b = make("b");
            a.write(FIXPLOR, A);
            a.sync_ok();
            b.sync_ok();

            let snapshot = rig.server.snapshot();
            b.write(FIXPLOR, B);
            b.sync_ok();
            rig.server.restore(snapshot);
            rig.server
                .share_write_unnoticed(&rig.folder, FIXPLOR, A.as_bytes());
            rig.server.share_notice(&rig.folder);

            let report = b.sync();
            let Status::NeedsConfirm(change) = report.status else {
                panic!("not asked: {report:?}");
            };
            assert_eq!(b.read(FIXPLOR).as_deref(), Some(B), "kept until answered");
            let expected = if undo {
                b.engine().revert(&change.token).expect("undo");
                B
            } else {
                b.engine().approve(&change.token).expect("approve");
                A
            };
            b.sync();
            b.sync();
            assert_eq!(b.read(FIXPLOR).as_deref(), Some(expected), "undo: {undo}");
            assert_eq!(rig.share()[FIXPLOR], expected, "undo: {undo}");
        }
    }
}

#[test]
fn the_state_may_be_in_the_part_which_is_not_synchronised() {
    let rig = rig();
    let mut a = device(&rig, "a");
    drop(a.take_engine());
    a.state_db = a.path("pinohub/local/sync/state/apps.db");
    fs::create_dir_all(a.state_db.parent().expect("parent")).expect("folder");
    let mut engine = Engine::open(a.config(), a.remote.clone()).expect("open");
    a.write(FIXPLOR, A);
    engine.sync_once().expect("sync");
    assert_eq!(rig.share().keys().collect::<Vec<_>>(), [FIXPLOR]);
    drop(engine);

    // any other folder must not hold its own state
    let mut config = a.config();
    config.app_settings = false;
    assert!(Engine::open(config, a.remote.clone()).is_err());
}
