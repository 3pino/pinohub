use std::sync::{Arc, Mutex};

use clap::Parser;
use pinohub_sync_ipc::{serve, Server};

use super::*;
use crate::args::{Cli, Command};

fn view() -> Value {
    json!({
        "attention": 2,
        "unreadable": false,
        "folders": [
            {
                "id": "f1", "name": "notes", "path": "notes", "root": "~/notes\u{1b}",
                "state": "confirm", "paused": false, "removing": false, "conflicts": 1, "problems": 2,
                "confirm": { "token": "t1", "source": "this", "deleted": 240, "changed": 0, "added": 0,
                    "rolledBack": false },
                "policy": "manual", "lastSyncedMs": null, "watchFailed": false, "appSettings": false,
                "outdated": [],
            },
            {
                "id": "f2", "name": "docs", "path": "a/docs", "root": "~/docs", "state": "up_to_date",
                "paused": false, "conflicts": 0, "problems": 0, "confirm": null, "policy": null,
                "lastSyncedMs": 0, "appSettings": false, "outdated": [],
            },
        ],
    })
}

fn server() -> Value {
    let folder = |id: &str, path: &str, name: &str| {
        json!({
            "id": id, "name": name, "path": path, "files": 3, "bytes": 2048,
            "devices": [
                { "id": "other", "name": "kaz", "status": "behind", "pending": 3 },
                { "id": "me", "name": "cucum", "status": "latest", "pending": 0 },
            ],
        })
    };
    json!({
        "state": "ok",
        "me": "me",
        "folders": [folder("f1", "notes", "notes"), folder("r1", "photos", "photos"),
            folder("r2", "b/docs", "docs")],
        "appSettings": { "state": "ok", "folder": null },
    })
}

fn check(different: u64) -> Value {
    json!({
        "exists": false, "localFiles": 120, "localBytes": 3_565_000, "remoteKnown": true,
        "remoteFiles": 2, "remoteBytes": 10, "different": different, "differentPaths": ["a.md"],
        "localOnly": 0, "remoteOnly": 0, "localOnlyBytes": 0, "remoteOnlyBytes": 0, "unsyncable": 0,
        "excluded": 4, "id": null, "tools": ["Syncthing"], "policy": null, "all": null, "here": [],
    })
}

fn entry() -> Value {
    json!({
        "id": "c1", "kind": "sync", "device": "cucum", "thisDevice": true, "atMs": 0,
        "counts": { "added": 1, "changed": 2, "deleted": 0, "moved": 0 },
        "path": "memo.md", "files": 3, "targetMs": null, "gapAfter": false,
    })
}

fn side_of(device: &str, text: &str) -> Value {
    json!({ "device": device, "thisDevice": false, "timeMs": 0, "size": 3, "text": text })
}

fn answer(request: &Request) -> Response {
    Response::Ok(match request {
        Request::List { server: with } => {
            json!({ "view": view(), "server": with.then(server) })
        }
        Request::Check { path, .. } => check(u64::from(path == "differs")),
        Request::Add { .. } | Request::Revert { .. } => json!(true),
        Request::Remove { .. } | Request::SetPaused { .. } | Request::Restore { .. } => Value::Null,
        // One cycle which left a file over: the next listing says it is done
        Request::Now { .. } => {
            let mut view = view();
            view["folders"][1]["state"] = json!("syncing");
            view
        }
        Request::Affected { .. } => json!([{ "path": "a.md", "deleted": true }]),
        Request::History { .. } => json!({ "changes": [entry()], "next": "n1" }),
        Request::Change { .. } => json!({
            "change": entry(),
            "files": [{ "path": "sub/new.md", "action": "added",
                "after": { "hash": "h", "size": 3, "executable": false, "modifiedMs": 0 } }],
            "next": null,
        }),
        Request::TakeBack { .. } => json!({
            "reverted": 3, "skipped": 1, "failed": 0, "removed": 1, "later": 0,
        }),
        Request::Files { .. } => json!([
            { "path": "my memo.md", "atMs": 0, "deleted": false, "device": "kaz", "thisDevice": false },
        ]),
        Request::Versions { .. } => json!({
            "versions": [
                { "version": "v2", "atMs": 0, "device": "kaz", "thisDevice": false, "size": 3,
                    "current": true },
                { "version": "v1", "atMs": 0, "device": "", "thisDevice": false, "size": 2,
                    "current": false },
            ],
            "next": null,
        }),
        Request::Conflicts { .. } => json!([
            { "id": "k1", "path": "a.md", "atMs": 0, "device": "kaz", "thisDevice": false },
        ]),
        Request::Conflict { .. } => json!({
            "id": "k1", "path": "a.md", "kept": side_of("kaz", "theirs\n"),
            "current": side_of("cucum", "ours\n"), "currentVersion": "v2",
        }),
        Request::Excludes { .. } => json!({ "list": ["# kept", "photos/"], "outdated": [] }),
        _ => return Response::Error("cannot connect to the server".to_owned()),
    })
}

struct Test {
    dir: tempfile::TempDir,
    endpoint: Endpoint,
    asked: Arc<Mutex<Vec<Request>>>,
}

fn setup() -> Test {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let endpoint = Endpoint::from_path(dir.path().join("app").join("sync.sock"));
    #[cfg(windows)]
    let endpoint = Endpoint::from_pipe_name(format!(
        r"\\.\pipe\3pino-works-pinohub-cli-sync-test-{}",
        dev_ipc::new_secret().unwrap()
    ));
    Test {
        dir,
        endpoint,
        asked: Arc::default(),
    }
}

impl Test {
    fn serve(&self) -> Server {
        let asked = self.asked.clone();
        serve(self.endpoint.clone(), move |request| {
            let asked = asked.clone();
            async move {
                let response = answer(&request);
                asked.lock().unwrap().push(request);
                response
            }
        })
        .unwrap()
    }

    /// `typed`: what a person types when asked; None: nobody can answer.
    async fn run(&self, args: &[&str], typed: Option<&str>) -> (u8, String, String) {
        let args = ["3pino-works", "sync"].iter().chain(args);
        let Command::Sync(sync) = Cli::try_parse_from(args).unwrap().command else {
            panic!("not sync");
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_at(
            &self.endpoint,
            &sync,
            &mut typed.unwrap_or_default().as_bytes(),
            typed.is_some(),
            &mut out,
            &mut err,
        )
        .await;
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn taken(&self) -> Vec<Request> {
        let mut asked = self.asked.lock().unwrap();
        asked
            .drain(..)
            .filter(|r| !matches!(r, Request::List { .. }))
            .collect()
    }
}

#[track_caller]
fn has_lines(text: &str, lines: &[&str]) {
    for line in lines {
        assert!(text.lines().any(|l| l == *line), "{line}: {text}");
    }
}

#[tokio::test]
async fn says_when_pinohub_is_not_running() {
    let test = setup();
    let (code, out, err) = test.run(&[], None).await;
    assert_eq!((code, out.as_str()), (3, ""));
    assert_eq!(err, "error: Pinohub is not running\n");
    let (code, _, _) = test.run(&["pause"], None).await;
    assert_eq!(code, 3);
}

#[tokio::test]
async fn lists_the_folders_of_this_and_other_devices() {
    let test = setup();
    let _server = test.serve();

    let (code, out, err) = test.run(&[], None).await;
    assert_eq!(code, 0, "{err}");
    has_lines(
        &out,
        &[
            "app-settings: not on this device",
            "notes: needs confirmation, 1 conflict, 240 deleted, cannot sync 2 files, not synced yet",
            "  ~/notes\\u{1B} → public/notes",
            "photos: not on this device",
            "  public/b/docs",
        ],
    );
    assert!(!out.contains('\u{1b}'), "{out}");
    assert_eq!(test.run(&["list"], None).await.1, out);

    let (_, out, _) = test.run(&["list", "--json"], None).await;
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["folders"][0]["state"], "confirm");
    assert_eq!(value["server"]["me"], "me");

    let (code, out, err) = test.run(&["show", "photos"], None).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("Files: 3 files, 2.0 KB"), "{out}");
    assert!(
        out.find("cucum (this device): up to date") < out.find("kaz: 3 pending"),
        "{out}"
    );
}

#[tokio::test]
async fn showing_without_a_folder_shows_every_folder() {
    let test = setup();
    let _server = test.serve();

    let (code, out, err) = test.run(&["show"], None).await;
    assert_eq!(code, 0, "{err}");
    has_lines(
        &out,
        &[
            "app-settings: not on this device",
            "  On conflict: manual (choose by hand)",
            "photos: not on this device",
            "  public/b/docs",
        ],
    );
    assert!(out.contains("\ndocs: up to date, last sync "), "{out}");

    let (_, out, _) = test.run(&["show", "--json"], None).await;
    let value: Value = serde_json::from_str(&out).unwrap();
    let folders = value["folders"].as_array().unwrap();
    assert_eq!(folders.len(), 5, "{out}");
    assert_eq!(folders[1]["folder"]["id"], "f1");
    assert_eq!(folders[3]["server"]["id"], "r1");

    let (code, _, err) = test.run(&["show", "nothing"], None).await;
    assert_eq!(code, 1, "{err}");
    has_lines(
        &err,
        &[
            "error: no folder named nothing",
            "  app-settings",
            "  notes  needs confirmation",
            "  photos  not on this device",
            // two folders are named docs
            "  public/b/docs  not on this device",
            "  public/a/docs  up to date",
        ],
    );
}

#[tokio::test]
async fn a_folder_is_named_by_its_name_or_its_place_of_the_share() {
    let test = setup();
    let _server = test.serve();

    for name in ["notes", "public/notes", "notes/"] {
        let (code, _, err) = test.run(&["pause", name], None).await;
        assert_eq!(code, 0, "{err}");
        assert!(matches!(
            test.taken().as_slice(),
            [Request::SetPaused { id, paused: true }] if id == "f1"
        ));
    }
    let (code, _, err) = test.run(&["pause", "photos"], None).await;
    assert_eq!(code, 1, "{err}");
    has_lines(
        &err,
        &[
            "error: photos is not on this device",
            "Get it with: 3pino-works sync download photos",
        ],
    );
    let (code, _, err) = test.run(&["pause", "nothing"], None).await;
    assert_eq!(code, 1, "{err}");
    has_lines(
        &err,
        &[
            "error: no folder named nothing",
            "Folders on this device:",
            "  notes  needs confirmation",
            "  docs  up to date",
            "Example: 3pino-works sync pause notes",
        ],
    );
    assert!(test.taken().is_empty());
}

#[tokio::test]
async fn a_command_without_a_folder_says_which_there_are() {
    let test = setup();
    let _server = test.serve();

    for command in [
        "pause",
        "resume",
        "remove",
        "policy",
        "confirm",
        "conflicts",
        "resolve",
        "problems",
        "history",
        "undo",
        "rollback",
        "versions",
        "restore",
        "exclude",
    ] {
        let (code, out, err) = test.run(&[command], None).await;
        assert_eq!((code, out.as_str()), (2, ""), "{command}: {err}");
        let example = format!("Example: 3pino-works sync {command} notes");
        has_lines(
            &err,
            &[
                "error: give a folder",
                "  notes  needs confirmation",
                "  docs  up to date",
                &example,
            ],
        );
        assert!(test.taken().is_empty(), "{command}");
    }
    let (_, _, err) = test.run(&["exclude", "add", "my photos/"], None).await;
    has_lines(
        &err,
        &["Example: 3pino-works sync exclude notes add \"my photos/\""],
    );

    let (code, _, err) = test.run(&["download"], None).await;
    assert_eq!(code, 2, "{err}");
    has_lines(
        &err,
        &[
            "Folders not on this device:",
            "  photos  3 files, 2.0 KB",
            "  docs  3 files, 2.0 KB",
            "Example: 3pino-works sync download photos",
        ],
    );
    let (code, _, err) = test.run(&["download", "nothing"], None).await;
    assert_eq!(code, 1, "{err}");
    has_lines(
        &err,
        &[
            "error: no folder named nothing",
            "  photos  3 files, 2.0 KB",
        ],
    );
    assert!(test.taken().is_empty());
}

#[tokio::test]
async fn a_command_without_another_value_says_where_it_is_from() {
    let test = setup();
    let _server = test.serve();

    let (code, _, err) = test.run(&["add"], None).await;
    assert_eq!(code, 2);
    has_lines(&err, &["Example: 3pino-works sync add ~/notes"]);

    for command in ["undo", "rollback"] {
        let (code, _, err) = test.run(&[command, "notes"], None).await;
        assert_eq!(code, 2, "{err}");
        let example = format!("Example: 3pino-works sync {command} notes c1");
        has_lines(
            &err,
            &[
                "Changes:",
                &example,
                "More: 3pino-works sync history notes --before n1",
            ],
        );
        assert!(err.contains("\n  c1  "), "{err}");
        assert!(matches!(test.taken().as_slice(), [Request::History { .. }]));
    }
    let (code, out, _) = test.run(&["history", "notes"], None).await;
    assert_eq!(code, 0);
    has_lines(&out, &["More: 3pino-works sync history notes --before n1"]);
    let (code, _, err) = test.run(&["history", "notes", "c1", "x"], None).await;
    assert_eq!(code, 1);
    has_lines(
        &err,
        &[
            "error: the change has no file x",
            "  sub/new.md  added",
            "Example: 3pino-works sync history notes c1 sub/new.md",
        ],
    );
    test.taken();

    let (code, _, err) = test.run(&["restore", "notes"], None).await;
    assert_eq!(code, 2, "{err}");
    has_lines(
        &err,
        &["Example: 3pino-works sync restore notes \"my memo.md\""],
    );
    let (code, _, err) = test.run(&["restore", "notes", "a.md"], None).await;
    assert_eq!(code, 2, "{err}");
    has_lines(&err, &["Example: 3pino-works sync restore notes a.md v1"]);
    let (code, _, err) = test.run(&["restore", "notes", "a.md", "v9"], None).await;
    assert_eq!(code, 1, "{err}");
    has_lines(&err, &["error: no version v9", "Versions:"]);
    test.taken();
    let (code, out, err) = test.run(&["restore", "notes", "a.md", "v1"], None).await;
    assert_eq!((code, out.as_str()), (0, "Restored\n"), "{err}");
    assert!(matches!(
        test.taken().as_slice(),
        [_, Request::Restore { current_version: Some(current), .. }] if current == "v2"
    ));

    let (code, _, err) = test.run(&["resolve", "notes"], None).await;
    assert_eq!(code, 2, "{err}");
    has_lines(&err, &["Example: 3pino-works sync resolve notes a.md"]);
    let (code, out, err) = test.run(&["resolve", "notes", "a.md"], None).await;
    assert_eq!(code, 2, "{err}");
    has_lines(&out, &["--- current", "+++ other", "-ours", "+theirs"]);
    has_lines(
        &err,
        &["Example: 3pino-works sync resolve notes a.md current"],
    );
    let (code, _, err) = test
        .run(&["resolve", "notes", "b.md", "current"], None)
        .await;
    assert_eq!(code, 1, "{err}");
    has_lines(&err, &["error: no conflict for b.md", "Conflicts:"]);
    assert!(!test
        .taken()
        .iter()
        .any(|r| matches!(r, Request::Resolve { .. })));

    for (args, example) in [
        (
            &["exclude", "notes", "add"][..],
            "Example: 3pino-works sync exclude notes add photos/ \"android: videos/\"",
        ),
        (
            &["exclude", "notes", "remove"],
            "Example: 3pino-works sync exclude notes remove photos/",
        ),
        (
            &["exclude", "notes", "set"],
            "Example: 3pino-works sync exclude notes set list.txt",
        ),
    ] {
        let (code, _, err) = test.run(args, None).await;
        assert_eq!(code, 2, "{err}");
        has_lines(&err, &[example]);
    }
    assert!(!test
        .taken()
        .iter()
        .any(|r| matches!(r, Request::EditExcludes { .. })));
}

#[tokio::test]
async fn adding_shows_the_counts_and_waits_for_a_yes() {
    let test = setup();
    let _server = test.serve();
    let root = test.dir.path().join("photos2");
    std::fs::create_dir(&root).unwrap();
    let root = root.to_str().unwrap();

    let (code, out, err) = test.run(&["add", root], None).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("Add --yes to run it"), "{err}");
    has_lines(
        &out,
        &[
            "Upload: 120 files, 3.4 MB",
            "On the share: 2 files, 10 B",
            "Excluded: 4 files",
            "This folder is synced by Syncthing",
        ],
    );
    assert!(matches!(test.taken().as_slice(), [Request::Check { .. }]));

    let (code, out, _) = test.run(&["add", root, "--json"], Some("y\n")).await;
    assert_eq!(code, 1);
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["done"], false);
    assert_eq!(value["check"]["localFiles"], 120);
    assert!(matches!(test.taken().as_slice(), [Request::Check { .. }]));

    let (code, _, err) = test.run(&["add", root], Some("n\n")).await;
    assert_eq!(code, 1);
    assert!(
        err.contains("Start syncing? [y/N]") && err.contains("Cancelled"),
        "{err}"
    );
    assert!(matches!(test.taken().as_slice(), [Request::Check { .. }]));

    for (args, typed) in [
        (&["add", root][..], Some("y\n")),
        (&["add", root, "--yes"], None),
    ] {
        let (code, out, err) = test.run(args, typed).await;
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Sync started"), "{out}");
        assert!(matches!(
            test.taken().as_slice(),
            [Request::Check { .. }, Request::Add { path, if_empty: true, choice: None, .. }]
                if path == "photos2"
        ));
    }

    let (code, out, err) = test
        .run(&["add", root, "--share", "public/differs", "--yes"], None)
        .await;
    assert_eq!(code, 2, "{err}");
    assert!(
        out.contains("Different: 1 file") && err.contains("--differ"),
        "{out}{err}"
    );
    assert!(matches!(test.taken().as_slice(), [Request::Check { .. }]));
    let (code, _, err) = test
        .run(
            &[
                "add", root, "--share", "differs", "--differ", "upload", "--yes",
            ],
            None,
        )
        .await;
    assert_eq!(code, 0, "{err}");
    assert!(matches!(
        test.taken().as_slice(),
        [
            _,
            Request::Add {
                choice: Some(Differ::Upload),
                ..
            }
        ]
    ));

    let (code, _, err) = test.run(&["add", "/no/such/folder"], None).await;
    assert_eq!(code, 1, "{err}");
    assert!(test.taken().is_empty());
}

#[tokio::test]
async fn now_answers_when_nothing_is_left_over() {
    let test = setup();
    let _server = test.serve();

    let (code, out, err) = test.run(&["now", "docs"], None).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("docs: up to date"), "{out}");
    assert!(matches!(test.taken().as_slice(), [Request::Now { .. }]));

    let (code, out, _) = test.run(&["now"], None).await;
    assert_eq!(code, 1, "{out}");
}

#[tokio::test]
async fn now_ends_when_only_files_which_cannot_be_synced_are_left() {
    fn stuck() -> Value {
        let mut view = view();
        view["folders"][1]["state"] = json!("syncing");
        view["folders"][1]["stalled"] = json!(true);
        view["folders"][1]["problems"] = json!(1);
        view
    }
    let test = setup();
    let _server = serve(test.endpoint.clone(), |request| async move {
        Response::Ok(match request {
            Request::List { .. } => json!({ "view": stuck(), "server": null }),
            _ => stuck(),
        })
    })
    .unwrap();

    let (code, out, err) = test.run(&["now", "docs"], None).await;
    assert_eq!(code, 1, "{err}");
    assert!(out.starts_with("docs: syncing, cannot sync 1 file"), "{out}");
}

#[tokio::test]
async fn bringing_back_deleted_files_only_is_not_asked() {
    let test = setup();
    let _server = test.serve();

    let (code, out, err) = test.run(&["confirm", "notes", "undo"], None).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.ends_with("Undone\n"), "{out}");
    assert!(matches!(
        test.taken().as_slice(),
        [Request::Affected { .. }, Request::Revert { id, token }] if id == "f1" && token == "t1"
    ));

    let (code, _, err) = test.run(&["confirm", "notes", "apply"], None).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("--yes"), "{err}");
}

#[tokio::test]
async fn what_the_screen_asks_about_is_asked() {
    let test = setup();
    let _server = test.serve();

    let (code, out, err) = test.run(&["remove", "notes"], None).await;
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        out,
        "notes: Remove from this device?\nThe files are kept.\n"
    );
    assert!(test.taken().is_empty());
    let (code, out, err) = test.run(&["remove", "notes", "--all", "--yes"], None).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.ends_with("Removed\n"), "{out}");
    assert!(matches!(
        test.taken().as_slice(),
        [Request::Remove { id, all: true }] if id == "f1"
    ));

    let (code, out, err) = test.run(&["undo", "notes", "c1"], None).await;
    assert_eq!(code, 1, "{err}");
    for text in [
        "Undo 3 changes of ",
        "Files to be deleted: 1",
        "Left out as changed later: 1",
    ] {
        assert!(out.contains(text), "{text}: {out}");
    }
    assert!(matches!(
        test.taken().as_slice(),
        [
            Request::Change { .. },
            Request::TakeBack {
                preview: true,
                mode: RevertMode::Undo,
                ..
            }
        ]
    ));

    let (code, out, err) = test
        .run(&["undo", "notes", "c1", "sub/new.md"], Some("y\n"))
        .await;
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("Delete new.md?") && !out.contains("Files to be deleted"),
        "{out}"
    );
    assert!(matches!(
        test.taken().as_slice(),
        [_, _, Request::TakeBack { preview: false, mode: RevertMode::File, path: Some(path), .. }]
            if path == "sub/new.md"
    ));

    let (code, _, err) = test.run(&["problems", "notes"], None).await;
    assert_eq!(code, 1);
    assert_eq!(err, "error: cannot connect to the server\n");
}
