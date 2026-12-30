//! The commands against a stand-in for the running Pinohub, which keeps what it was asked.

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

fn answer(request: &Request) -> Response {
    Response::Ok(match request {
        Request::List { server: with } => {
            json!({ "view": view(), "server": with.then(server) })
        }
        Request::Check { path, .. } => check(u64::from(path == "differs")),
        Request::Add { .. } | Request::Revert { .. } => json!(true),
        Request::Remove { .. } | Request::SetPaused { .. } => Value::Null,
        // One cycle which left a file over: the next listing says it is done
        Request::Now { .. } => {
            let mut view = view();
            view["folders"][1]["state"] = json!("syncing");
            view
        }
        Request::Affected { .. } => json!([{ "path": "a.md", "deleted": true }]),
        Request::Change { .. } => json!({
            "change": {
                "id": "c1", "kind": "sync", "device": "cucum", "thisDevice": true, "atMs": 0,
                "counts": { "added": 1, "changed": 2, "deleted": 0, "moved": 0 },
                "path": "memo.md", "files": 3, "targetMs": null, "gapAfter": false,
            },
            "files": [{ "path": "sub/new.md", "action": "added",
                "after": { "hash": "h", "size": 3, "executable": false, "modifiedMs": 0 } }],
            "next": null,
        }),
        Request::TakeBack { .. } => json!({
            "reverted": 3, "skipped": 1, "failed": 0, "removed": 1, "later": 0,
        }),
        _ => return Response::Error("サーバーに接続できません".to_owned()),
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

    /// What was asked since the last call, without the listings.
    fn taken(&self) -> Vec<Request> {
        let mut asked = self.asked.lock().unwrap();
        asked
            .drain(..)
            .filter(|r| !matches!(r, Request::List { .. }))
            .collect()
    }
}

#[tokio::test]
async fn says_when_pinohub_is_not_running() {
    let test = setup();
    let (code, out, err) = test.run(&[], None).await;
    assert_eq!((code, out.as_str()), (3, ""));
    assert!(err.contains("Pinohub が起動していません"), "{err}");
}

#[tokio::test]
async fn lists_the_folders_of_this_and_other_devices() {
    let test = setup();
    let _server = test.serve();

    let (code, out, err) = test.run(&[], None).await;
    assert_eq!(code, 0, "{err}");
    for line in [
        "アプリの設定: このデバイスに未追加",
        "notes: 確認が必要、競合 1 件、削除 240 件、同期できないファイル 2 件、未同期",
        "  ~/notes\\u{1B} → public/notes",
        "photos: このデバイスに未追加",
        "  public/b/docs",
    ] {
        assert!(out.lines().any(|l| l == line), "{line}: {out}");
    }
    assert!(!out.contains('\u{1b}'), "{out}");

    let (_, out, _) = test.run(&["--json"], None).await;
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["folders"][0]["state"], "confirm");
    assert_eq!(value["server"]["me"], "me");

    let (code, out, err) = test.run(&["show", "photos"], None).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("ファイル: 3 件　2.0 KB"), "{out}");
    // this device's first
    assert!(
        out.find("cucum（このデバイス）: 最新") < out.find("kaz: 未反映 3 件"),
        "{out}"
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
    assert!(err.contains("このデバイスに未追加です"), "{err}");
    let (code, _, err) = test.run(&["pause", "nothing"], None).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("フォルダがありません"), "{err}");
    assert!(test.taken().is_empty());
}

#[tokio::test]
async fn adding_shows_the_counts_and_waits_for_a_yes() {
    let test = setup();
    let _server = test.serve();
    let root = test.dir.path().join("photos2");
    std::fs::create_dir(&root).unwrap();
    let root = root.to_str().unwrap();

    // Nobody can answer: shown, and nothing is done
    let (code, out, err) = test.run(&["add", root], None).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("--yes を付けると実行します"), "{err}");
    for line in [
        "アップロード: 120 件　3.4 MB",
        "共有のファイル: 2 件　10 B",
        "対象外: 4 件",
        "Syncthing が同期しているフォルダです",
    ] {
        assert!(out.lines().any(|l| l == line), "{line}: {out}");
    }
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
        err.contains("開始しますか？ [y/N]") && err.contains("中止しました"),
        "{err}"
    );
    assert!(matches!(test.taken().as_slice(), [Request::Check { .. }]));

    for (args, typed) in [
        (&["add", root][..], Some("y\n")),
        (&["add", root, "--yes"], None),
    ] {
        let (code, out, err) = test.run(args, typed).await;
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("同期を開始しました"), "{out}");
        assert!(matches!(
            test.taken().as_slice(),
            [Request::Check { .. }, Request::Add { path, if_empty: true, choice: None, .. }]
                if path == "photos2"
        ));
    }

    // Which side's content is taken is not guessed
    let (code, out, err) = test
        .run(&["add", root, "--share", "public/differs", "--yes"], None)
        .await;
    assert_eq!(code, 2, "{err}");
    assert!(
        out.contains("内容が違うファイル: 1 件") && err.contains("--differ"),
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
    assert!(out.starts_with("docs: 最新"), "{out}");
    assert!(matches!(test.taken().as_slice(), [Request::Now { .. }]));

    // A change which waits for a person is not synchronised
    let (code, out, _) = test.run(&["now"], None).await;
    assert_eq!(code, 1, "{out}");
}

#[tokio::test]
async fn bringing_back_deleted_files_only_is_not_asked() {
    let test = setup();
    let _server = test.serve();

    let (code, out, err) = test.run(&["confirm", "notes", "undo"], None).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.ends_with("元に戻しました\n"), "{out}");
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
        "notes: このデバイスで解除しますか？\nファイルは残ります。\n"
    );
    assert!(test.taken().is_empty());
    let (code, out, err) = test.run(&["remove", "notes", "--all", "--yes"], None).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.ends_with("解除しました\n"), "{out}");
    assert!(matches!(
        test.taken().as_slice(),
        [Request::Remove { id, all: true }] if id == "f1"
    ));

    let (code, out, err) = test.run(&["undo", "notes", "c1"], None).await;
    assert_eq!(code, 1, "{err}");
    for text in [
        "の変更 3 件を取り消しますか？",
        "1 件を削除します。",
        "後で変更された 1 件は除きます。",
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

    // One file which the entry added is deleted by taking it back
    let (code, out, err) = test
        .run(&["undo", "notes", "c1", "sub/new.md"], Some("y\n"))
        .await;
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("new.md を削除しますか？") && !out.contains("件を削除します"),
        "{out}"
    );
    assert!(matches!(
        test.taken().as_slice(),
        [_, _, Request::TakeBack { preview: false, mode: RevertMode::File, path: Some(path), .. }]
            if path == "sub/new.md"
    ));

    // An error of the app is shown as it is
    let (code, _, err) = test.run(&["problems", "notes"], None).await;
    assert_eq!(code, 1);
    assert_eq!(err, "エラー: サーバーに接続できません\n");
}
