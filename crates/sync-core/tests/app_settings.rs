//! 「アプリの設定」: the apps' common folder, of which only the settings and the drafts are synchronised.

use std::fs;
use std::sync::{Arc, Mutex};

use pinohub_sync_core::testing::{Device, HttpMemoryServer, Rig};
use pinohub_sync_core::{Engine, JoinChoice, ProblemKind, Status, Step};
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
fn the_themes_and_their_choice_go_to_the_other_devices() {
    const CHOICE: &str = "shared/settings.jsonc";
    const THEME: &str = "shared/themes/さくら.css";
    let rig = rig();
    let mut a = device(&rig, "a");
    let mut b = device(&rig, "b");
    a.write(CHOICE, "{\"theme\":\"さくら\"}\n");
    a.write(THEME, ":root[data-app]{}");
    a.write("shared/settings.lock", "");
    a.sync_ok();
    b.sync_ok();
    assert_eq!(b.read(CHOICE), a.read(CHOICE));
    assert_eq!(b.read(THEME).as_deref(), Some(":root[data-app]{}"));
    assert!(!b.exists("shared/settings.lock"));

    // a deleted theme is deleted on the other devices too
    a.remove(THEME);
    a.sync_ok();
    b.sync_ok();
    assert!(!b.exists(THEME));
    assert!(b.exists(CHOICE));
}

#[test]
fn a_theme_made_before_the_servers_of_its_name_arrived_takes_the_servers() {
    const THEME: &str = "shared/themes/さくら.css";
    let rig = rig();
    let mut a = device(&rig, "a");
    let mut b = device(&rig, "b");
    b.sync_ok();
    a.write(THEME, "a { color: red; }");
    a.sync_ok();

    // as when the second device takes over the same theme of the server before it has the first one's
    b.write(THEME, "a {}");
    b.sync_ok();
    b.sync_ok();
    assert_eq!(b.read(THEME).as_deref(), Some("a { color: red; }"));
    assert!(rig.server_has("a {}"), "what was replaced is kept");
    a.sync_ok();
    assert_eq!(a.read(THEME).as_deref(), Some("a { color: red; }"));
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

const WIDFULL: &str = "widfull/settings.jsonc";
const W: &str = "{\"version\":1,\"backgroundDim\":10}\n";
const W2: &str = "{\"version\":1,\"backgroundDim\":20}\n";
const W3: &str = "{\"version\":1,\"backgroundDim\":30}\n";

/// A phone, and the apps its host says are ready.
fn phone(rig: &Rig, name: &str) -> (Device, Arc<Mutex<Vec<&'static str>>>) {
    let mut device = rig.app_settings_device(name);
    let ready = Arc::new(Mutex::new(vec!["fixplor", "widfull"]));
    device.on_a_phone(&ready);
    (device, ready)
}

fn download(device: &mut Device) {
    device
        .engine()
        .set_join_choice(JoinChoice::Download)
        .expect("choose");
    device.sync_ok();
    device.sync_ok();
}

#[test]
fn a_phone_synchronises_only_the_settings_of_its_shared_storage() {
    let rig = rig();
    let mut pc = device(&rig, "pc");
    for path in [FIXPLOR, OFFSAVE, DISNANS, DRAFT] {
        pc.write(path, A);
    }
    pc.sync_ok();

    // what is here of other apps, Kakiume's too, is left as it is
    let (mut b, ready) = phone(&rig, "b");
    // even a host which names them
    *ready.lock().unwrap() = vec!["fixplor", "widfull", "disnans", "offsave", "kakiume"];
    b.write(OFFSAVE, B);
    b.write("kakiume/settings.jsonc", B);
    b.write("kakiume/learning.tsv", "mine");
    b.write("fixplor/secrets/dav-creds.json", "mine");
    download(&mut b);
    assert_eq!(b.read(FIXPLOR).as_deref(), Some(A));
    assert_eq!(b.read(OFFSAVE).as_deref(), Some(B));
    assert!(!b.exists(DISNANS));
    assert!(!b.exists(DRAFT));

    b.write(WIDFULL, W);
    b.sync_ok();
    pc.sync_ok();
    assert_eq!(pc.read(WIDFULL).as_deref(), Some(W));
    let mut expected = [DRAFT, DISNANS, FIXPLOR, OFFSAVE, WIDFULL];
    expected.sort_unstable();
    assert_eq!(rig.share().keys().collect::<Vec<_>>(), expected);
    for path in [DRAFT, DISNANS, FIXPLOR, OFFSAVE] {
        assert_eq!(rig.share()[path], A, "{path}");
        assert_eq!(pc.read(path).as_deref(), Some(A), "{path}");
    }
    assert!(!rig.server_has("mine"));
}

#[test]
fn a_phone_takes_the_themes_and_sends_its_choice() {
    const CHOICE: &str = "shared/settings.jsonc";
    const THEME: &str = "shared/themes/さくら.css";
    let rig = rig();
    let mut pc = device(&rig, "pc");
    pc.write(CHOICE, "{\"theme\":\"さくら\"}\n");
    pc.write(THEME, ":root[data-app]{}");
    pc.sync_ok();

    let (mut b, ready) = phone(&rig, "b");
    *ready.lock().unwrap() = vec!["shared"];
    download(&mut b);
    assert_eq!(b.read(THEME).as_deref(), Some(":root[data-app]{}"));
    assert_eq!(b.read(CHOICE), pc.read(CHOICE));

    b.write(CHOICE, "{\"theme\":\"\"}\n");
    b.sync_ok();
    pc.sync_ok();
    assert_eq!(pc.read(CHOICE), b.read(CHOICE));
}

#[test]
fn what_is_missing_on_a_phone_is_no_deletion() {
    let rig = rig();
    let (mut a, _) = phone(&rig, "a");
    let (mut b, _) = phone(&rig, "b");
    a.write(FIXPLOR, A);
    a.write(WIDFULL, W);
    a.sync_ok();
    download(&mut b);

    b.remove(FIXPLOR);
    b.remove("widfull");
    b.sync_ok();
    b.sync_ok();
    a.sync_ok();
    for device in [&a, &b] {
        assert_eq!(device.read(FIXPLOR).as_deref(), Some(A));
        assert_eq!(device.read(WIDFULL).as_deref(), Some(W));
    }
    assert_eq!(rig.share()[FIXPLOR], A);
    assert_eq!(rig.share()[WIDFULL], W);

    // a file cut off in the middle of being written reaches nobody
    let cut = "{\"version\":1,\"backgroundDim\":";
    b.write(WIDFULL, cut);
    b.sync();
    a.sync_ok();
    assert_eq!(b.read(WIDFULL).as_deref(), Some(cut));
    assert_eq!(a.read(WIDFULL).as_deref(), Some(W));
}

#[test]
fn an_app_to_be_updated_is_left_alone_on_a_phone() {
    let rig = rig();
    let (mut a, _) = phone(&rig, "a");
    a.write(WIDFULL, W);
    a.sync_ok();

    let (mut b, ready) = phone(&rig, "b");
    *ready.lock().unwrap() = vec!["fixplor"];
    b.write(WIDFULL, W2);
    download(&mut b);
    assert_eq!(b.read(WIDFULL).as_deref(), Some(W2));
    assert_eq!(rig.share()[WIDFULL], W);

    // updated: the server's arrives, and what was here is kept as a version
    ready.lock().unwrap().push("widfull");
    b.sync_ok();
    b.sync_ok();
    assert_eq!(b.read(WIDFULL).as_deref(), Some(W));
    assert_eq!(rig.share()[WIDFULL], W);
    assert!(rig.server_has(W2));

    // and the other way: what an older version writes meanwhile is not sent
    *ready.lock().unwrap() = vec!["fixplor"];
    b.write(WIDFULL, W3);
    b.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert_eq!(a.read(WIDFULL).as_deref(), Some(W));
    assert_eq!(b.read(WIDFULL).as_deref(), Some(W3));
}

#[test]
fn changes_of_two_phones_at_once_both_stay() {
    let rig = Rig::with(
        HttpMemoryServer::start(),
        FolderSettings {
            conflict: ConflictPolicy::Latest,
            ..FolderSettings::default()
        },
    );
    let (mut a, _) = phone(&rig, "a");
    let (mut b, _) = phone(&rig, "b");
    a.write(WIDFULL, W);
    a.sync_ok();
    download(&mut b);

    a.write(WIDFULL, W2);
    b.write(WIDFULL, W3);
    a.sync_ok();
    b.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert_eq!(a.read(WIDFULL), b.read(WIDFULL));
    for content in [W2, W3] {
        assert!(rig.server_has(content), "{content}");
    }
}

#[test]
fn a_server_which_does_not_take_widfulls_file_is_not_sent_it() {
    let server = Arc::new(HttpMemoryServer::new());
    let rig = Rig::new(server.clone());
    server.set_apps_unsaid(&rig.folder, true);
    let (mut a, _) = phone(&rig, "a");
    a.write(FIXPLOR, A);
    a.write(WIDFULL, W);
    let report = a.sync_ok();
    assert!(report.problems.is_empty(), "{report:?}");
    assert_eq!(rig.share().keys().collect::<Vec<_>>(), [FIXPLOR]);

    // the server is updated
    server.set_apps_unsaid(&rig.folder, false);
    a.sync_ok();
    a.sync_ok();
    assert_eq!(rig.share()[WIDFULL], W);
    assert_eq!(a.read(WIDFULL).as_deref(), Some(W));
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

const LEARNING: &str = "kakiume/app/learning.tsv";
const WORDS: &str = "kakiume/user/user_dictionary.tsv";
const HEAD: &str = "# kakiume-learning 1\n";
const MARKER: &str = "kakiume/app/local/pinohub-sync.json";

/// A device on which a version of Kakiume which this needs has run.
fn kakiume(rig: &Rig, name: &str) -> Device {
    let device = device(rig, name);
    device.write(
        "kakiume/app/local/migration-state.json",
        "{\"schemaVersion\":1,\"migratedIds\":[\"sync\"]}",
    );
    device
}

/// As the IME: only ever appends.
fn learn(device: &Device, lines: &str) {
    let text = device.read(LEARNING).unwrap_or_else(|| HEAD.to_owned());
    device.write(LEARNING, &(text + lines));
}

fn learned(device: &Device) -> Vec<String> {
    let mut lines: Vec<String> = device
        .read(LEARNING)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    lines.sort();
    lines
}

fn all_of(lines: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
    all.push(HEAD.trim_end().to_owned());
    all.sort();
    all
}

#[test]
fn what_two_devices_learned_apart_is_all_kept_on_both() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    let mut b = kakiume(&rig, "b");
    // both typed before either synchronised
    learn(&a, "R\ta1\nC\ta2\n");
    learn(&b, "R\tb1\n");
    a.sync_ok();
    b.sync_ok();
    a.sync_ok();
    let expected = all_of(&["R\ta1", "C\ta2", "R\tb1"]);
    assert_eq!(learned(&a), expected);
    assert_eq!(learned(&b), expected);
    // what was here stays where it was: the IME reads on from there
    assert!(a
        .read(LEARNING)
        .unwrap()
        .starts_with(&format!("{HEAD}R\ta1\nC\ta2\n")));
    assert!(b
        .read(LEARNING)
        .unwrap()
        .starts_with(&format!("{HEAD}R\tb1\n")));
    // it is not a file of the sync: no versions, and nothing of it in the folder
    assert!(!rig.share().contains_key(LEARNING));

    // and again, both while the other is away
    learn(&a, "R\ta3\n");
    learn(&b, "R\tb3\n");
    b.sync_ok();
    a.sync_ok();
    b.sync_ok();
    let expected = all_of(&["R\ta1", "C\ta2", "R\tb1", "R\ta3", "R\tb3"]);
    assert_eq!(learned(&a), expected);
    assert_eq!(learned(&b), expected);
    let settled = a.read(LEARNING);
    a.sync_ok();
    assert_eq!(a.read(LEARNING), settled);

    // a new device takes all of it, and one whose file was removed takes it again
    let mut c = kakiume(&rig, "c");
    c.sync_ok();
    assert_eq!(learned(&c), expected);
    a.remove(LEARNING);
    a.sync_ok();
    assert_eq!(learned(&a), expected);
}

#[test]
fn what_is_typed_while_the_learning_is_synchronised_is_kept() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    let mut b = kakiume(&rig, "b");
    learn(&a, "R\ta1\n");
    a.sync_ok();
    learn(&b, "R\tb1\n");
    // the IME writes a whole line, and begins another, after the server has answered
    let file = b.path(LEARNING);
    b.observe(move |step| {
        if matches!(step, Step::Journal(path) if path == LEARNING) {
            let text = fs::read_to_string(&file).unwrap();
            if !text.contains("R\tb2") {
                fs::write(&file, text + "R\tb2\nR\tb").unwrap();
            }
        }
    });
    b.sync_ok();
    b.observe(|_| {});
    assert_eq!(learned(&b), all_of(&["R\ta1", "R\tb1", "R\tb2", "R\tb"]));
    // what had begun stays on a line of its own, and what follows is whole
    let text = b.read(LEARNING).unwrap();
    b.write(LEARNING, &(text + "R\tb3\n"));
    b.sync_ok();
    a.sync_ok();
    for line in ["R\ta1", "R\tb1", "R\tb2", "R\tb3"] {
        assert!(learned(&a).iter().any(|l| l == line), "{line}");
        assert!(learned(&b).iter().any(|l| l == line), "{line}");
    }
}

#[test]
fn learning_which_a_server_lost_is_sent_again() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    learn(&a, "R\ta1\n");
    a.sync_ok();
    let snapshot = rig.server.snapshot();
    learn(&a, "R\ta2\n");
    a.sync_ok();
    rig.server.restore(snapshot);
    a.sync_ok();
    let mut b = kakiume(&rig, "b");
    b.sync_ok();
    assert_eq!(learned(&b), all_of(&["R\ta1", "R\ta2"]));
}

/// A list of words as Kakiume writes it.
fn words(lines: &str) -> String {
    format!("# kakiume-user-dictionary 1\n{lines}")
}

fn assert_words(devices: &[&Device], lines: &str) {
    for device in devices {
        assert_eq!(device.read(WORDS), Some(words(lines)), "{}", device.name);
    }
}

#[test]
fn a_removed_word_does_not_come_back_with_another_devices_change() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    let mut b = kakiume(&rig, "b");
    a.write(WORDS, &words("x\ny\n"));
    a.sync_ok();
    b.sync_ok();
    assert_words(&[&b], "x\ny\n");

    a.write(WORDS, &words("y\n"));
    b.write(WORDS, &words("x\ny\nz\n"));
    a.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert_words(&[&a, &b], "y\nz\n");

    // the other way round: the one which adds is first
    a.write(WORDS, &words("y\nz\nw\n"));
    b.write(WORDS, &words("z\n"));
    a.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert_words(&[&a, &b], "z\nw\n");
}

const TABLE: &str = "kakiume/user/romaji.tsv";
const DICTIONARY: &str = "kakiume/app/dictionaries/one.kdict";
const KAKIUME_SETTINGS: &str = "kakiume/settings.jsonc";
const SYNC_RECORD: &str = "{\"schemaVersion\":1,\"migratedIds\":[\"sync\"]}";

#[test]
fn a_kakiume_whose_files_have_not_moved_is_left_until_they_have() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    a.write(KAKIUME_SETTINGS, A);
    a.write(WORDS, &words("a\n"));
    a.write(TABLE, "a's table\n");
    learn(&a, "R\ta1\n");
    a.sync_ok();

    // The version which this needs has run, with the files still where a version before the move keeps them.
    let mut b = device(&rig, "b");
    let old = [
        ("kakiume/local/migration-state.json", SYNC_RECORD.to_owned()),
        (KAKIUME_SETTINGS, B.to_owned()),
        ("kakiume/user_dictionary.tsv", words("b\n")),
        ("kakiume/learning.tsv", format!("{HEAD}R\tb1\n")),
        ("kakiume/romaji.tsv", "b's table\n".to_owned()),
    ];
    for (path, content) in &old {
        b.write(path, content);
    }
    b.sync_ok();
    b.sync_ok();
    a.sync_ok();
    for (path, content) in &old {
        assert_eq!(b.read(path).as_ref(), Some(content), "{path}");
    }
    for made in ["kakiume/app", "kakiume/user"] {
        assert!(!b.exists(made), "{made}");
    }
    assert_words(&[&a], "a\n");

    // Kakiume moves them
    b.mkdir("kakiume/app");
    b.mkdir("kakiume/user");
    for (from, to) in [
        ("kakiume/local", "kakiume/app/local"),
        ("kakiume/user_dictionary.tsv", WORDS),
        ("kakiume/learning.tsv", LEARNING),
        ("kakiume/romaji.tsv", TABLE),
    ] {
        fs::rename(b.path(from), b.path(to)).unwrap();
    }
    b.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert_words(&[&a, &b], "a\nb\n");
    for device in [&a, &b] {
        assert_eq!(learned(device), all_of(&["R\ta1", "R\tb1"]));
        assert_eq!(device.read(TABLE).as_deref(), Some("a's table\n"));
        assert_eq!(device.read(KAKIUME_SETTINGS).as_deref(), Some(A));
    }
    assert!(rig.server_has("b's table\n") && rig.server_has(B));
}

#[test]
fn the_words_of_a_joining_pc_and_the_servers_are_all_kept() {
    for choice in [None, Some(JoinChoice::Download), Some(JoinChoice::Upload)] {
        let rig = rig();
        let mut a = kakiume(&rig, "a");
        a.write(WORDS, &words("a\n"));
        a.sync_ok();
        let mut b = kakiume(&rig, "b");
        b.write(WORDS, &words("b\n"));
        // 「開始」 does not ask which of the two lists to use
        let found = pinohub_sync_core::preview(&b.config(), b.remote.as_ref()).expect("preview");
        assert!(found.different_paths.is_empty(), "{found:?}");
        if let Some(choice) = choice {
            b.engine().set_join_choice(choice).expect("choose");
        }
        b.sync_ok();
        b.sync_ok();
        a.sync_ok();
        assert_words(&[&a, &b], "a\nb\n");
        assert!(rig.conflicts().is_empty(), "{choice:?}");
    }
}

#[test]
fn the_first_words_of_two_pcs_are_both_kept() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    let mut b = kakiume(&rig, "b");
    a.write(KAKIUME_SETTINGS, A);
    a.sync_ok();
    b.sync_ok();
    // both have started, neither has a list yet
    a.write(WORDS, &words("a\n"));
    b.write(WORDS, &words("b\n"));
    a.sync_ok();
    b.sync_ok();
    a.sync_ok();
    assert_words(&[&a, &b], "a\nb\n");
}

#[test]
fn a_folder_made_anew_takes_what_the_others_have_and_takes_nothing_from_them() {
    let files = [
        (KAKIUME_SETTINGS, A),
        (TABLE, "a's table\n"),
        (DICTIONARY, "dictionary"),
    ];
    // with empty folders, and with the files an installation starts with
    for defaults in [false, true] {
        let rig = rig();
        let mut a = kakiume(&rig, "a");
        for (path, content) in files {
            a.write(path, content);
        }
        a.write(WORDS, &words("a\n"));
        learn(&a, "R\ta1\n");
        a.sync_ok();
        let mut b = kakiume(&rig, "b");
        b.sync_ok();
        b.sync_ok();
        assert!(b.exists(DICTIONARY));

        // removed and set up again while Pinohub does not run
        b.remove("kakiume");
        b.write("kakiume/app/local/migration-state.json", SYNC_RECORD);
        b.mkdir("kakiume/user");
        b.mkdir("kakiume/app/dictionaries");
        if defaults {
            b.write(KAKIUME_SETTINGS, B);
            b.write(TABLE, "default\n");
            b.write(WORDS, &words(""));
            b.write(LEARNING, HEAD);
        }
        b.sync_ok();
        b.sync_ok();
        a.sync_ok();
        assert_words(&[&a, &b], "a\n");
        for device in [&a, &b] {
            for (path, content) in files {
                let found = device.read(path);
                assert_eq!(found.as_deref(), Some(content), "{} {path}", device.name);
            }
            assert_eq!(learned(device), all_of(&["R\ta1"]), "{}", device.name);
        }
    }
}

#[test]
fn a_list_of_words_which_is_empty_or_broken_takes_nothing_from_the_others() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    let mut b = kakiume(&rig, "b");
    a.write(WORDS, &words("x\ny\n"));
    a.sync_ok();
    b.sync_ok();
    for empty in ["", "\n"] {
        b.write(WORDS, empty);
        b.sync_ok();
        a.sync_ok();
        assert_words(&[&a, &b], "x\ny\n");
    }
    for broken in ["\0\0\0\0", "# kakiume-user-dic"] {
        b.write(WORDS, broken);
        let report = b.sync();
        assert!(
            report
                .problems
                .iter()
                .any(|p| p.path == WORDS && p.kind == ProblemKind::Unreadable),
            "{report:?}"
        );
        a.sync_ok();
        assert_words(&[&a], "x\ny\n");
        // it is left as it is
        assert_eq!(b.read(WORDS).as_deref(), Some(broken));
    }
}

/// A copy of the learning which was cut off takes no line from the others, and a broken line stops nothing.
#[test]
fn a_cut_off_copy_of_the_learning_loses_nothing() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    let mut b = kakiume(&rig, "b");
    learn(&a, "R\ta1\nT\t1-2\nR\ta2\n");
    a.sync_ok();
    b.sync_ok();
    b.write(LEARNING, &format!("{HEAD}R\ta1\nT\t1"));
    b.sync_ok();
    learn(&b, "R\tb1\n");
    b.sync_ok();
    a.sync_ok();
    for line in ["R\ta1", "T\t1-2", "R\ta2", "R\tb1"] {
        for device in [&a, &b] {
            let lines = learned(device);
            assert!(lines.iter().any(|l| l == line), "{} {line}", device.name);
        }
    }
}

#[test]
fn kakiume_is_left_until_a_version_which_this_needs_has_run() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    a.write("kakiume/settings.jsonc", A);
    a.write("kakiume/app/models/zenz.gguf", "model");
    a.write("kakiume/app/old/diag/keys.log", "typed");
    learn(&a, "R\ta1\n");
    a.sync_ok();
    assert!(a.exists(MARKER));
    assert_eq!(
        rig.share().keys().collect::<Vec<_>>(),
        ["kakiume/settings.jsonc"]
    );
    assert!(!rig.server_has("model") && !rig.server_has("typed"));

    let mut b = device(&rig, "b");
    b.write("kakiume/settings.jsonc", B);
    learn(&b, "R\tb1\n");
    b.sync_ok();
    assert!(!b.exists(MARKER));
    assert_eq!(b.read("kakiume/settings.jsonc").as_deref(), Some(B));
    assert_eq!(learned(&b), all_of(&["R\tb1"]));

    // the version runs: the server's settings are taken, and the learning is joined
    b.write(
        "kakiume/app/local/migration-state.json",
        "{\"schemaVersion\":1,\"migratedIds\":[\"sync\"]}",
    );
    b.sync_ok();
    b.sync_ok();
    assert!(b.exists(MARKER));
    assert_eq!(b.read("kakiume/settings.jsonc").as_deref(), Some(A));
    assert!(rig.server_has(B), "what was replaced is kept");
    assert_eq!(learned(&b), all_of(&["R\ta1", "R\tb1"]));
}

#[test]
fn dictionaries_are_transferred_one_a_cycle_after_the_other_files() {
    let rig = rig();
    let mut a = kakiume(&rig, "a");
    let mut b = kakiume(&rig, "b");
    let (one, two) = (
        "kakiume/app/dictionaries/one.kdict",
        "kakiume/app/dictionaries/two.kdict",
    );
    a.write(one, "first dictionary");
    a.write(two, "second dictionary");
    a.write(FIXPLOR, A);
    let report = a.sync();
    assert!(report.at_once, "{report:?}");
    assert_eq!(rig.share().keys().collect::<Vec<_>>(), [FIXPLOR, one]);
    let report = a.sync_ok();
    assert!(!report.at_once);
    assert_eq!(rig.share().len(), 3);

    let report = b.sync();
    assert!(report.at_once, "{report:?}");
    assert_eq!(b.read(FIXPLOR).as_deref(), Some(A));
    assert!(b.exists(one) && !b.exists(two));
    b.sync_ok();
    assert!(b.exists(two));
}
