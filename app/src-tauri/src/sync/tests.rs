use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use pinohub_sync_core::protocol::api::{ChangesQuery, Choice, RevertMode, UpdateFolder};
use pinohub_sync_core::protocol::history::APPEND_SYNC_MS;
use pinohub_sync_core::protocol::{
    ChangeKind, ChangedFile, ConflictPolicy, Content, EntryKind, FileAction, FolderSettings,
};
use pinohub_sync_core::testing::{HttpMemoryServer, TestServer};
use pinohub_sync_core::{Gate, Hold, HttpRemote, JoinChoice, Remote, Triggers};
use pinohub_sync_ipc::{Content as Side, Endpoint, ExcludeEdit, Request, Response};
use reqwest::blocking::Client;
use serde_json::{json, Value};

use super::host::{
    mistakes, turn, AskApps, Chosen, Compare, Mounted, Options, PhoneApps, SideRef, SyncHost,
};
use super::pc::private_dirs;
use super::remote::{lock, Server};
use super::tree;
use super::view::{FolderView, State};
use super::Picked;

/// The address of the server set on a PC, which a test can change. While the second lock is held, requests do not
/// go on. Then the PC's id, and what runs before each request, on the thread which makes it: after an error of it
/// the request is not sent.
struct Address(
    Mutex<String>,
    Mutex<()>,
    AtomicUsize,
    &'static str,
    Mutex<Option<BeforeRequest>>,
);

type BeforeRequest = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

impl Server for Address {
    fn url(&self) -> String {
        lock(&self.0).clone()
    }
    fn client(&self) -> Result<Client, String> {
        self.2.fetch_add(1, Ordering::SeqCst);
        let before = lock(&self.4).clone();
        if let Some(before) = before {
            before()?;
        }
        drop(lock(&self.1));
        Client::builder()
            .no_proxy()
            .build()
            .map_err(|e| e.to_string())
    }
    fn device_id(&self) -> String {
        self.3.into()
    }
}

struct Pc {
    name: &'static str,
    dir: tempfile::TempDir,
    address: Arc<Address>,
    /// What holds the cycles back.
    held: Arc<Mutex<Option<Hold>>>,
    /// Its folders are on a card (a phone's); true: the card is taken out.
    card: Option<Arc<AtomicBool>>,
    /// Pinohub's own files are in the apps' common folder, as on an installed one.
    in_works: bool,
    /// It is a phone: the apps its Android says are ready, and those it says are old.
    phone: Option<PhoneSays>,
    host: Option<SyncHost>,
}

type PhoneSays = Arc<Mutex<(Vec<&'static str>, Vec<&'static str>)>>;

impl Pc {
    fn new(name: &'static str, server: &str) -> Self {
        Self::made(name, server, false)
    }

    fn made(name: &'static str, server: &str, in_works: bool) -> Self {
        let mut pc = Self {
            name,
            in_works,
            dir: tempfile::tempdir().unwrap(),
            address: Arc::new(Address(
                Mutex::new(server.to_owned()),
                Mutex::default(),
                AtomicUsize::default(),
                name,
                Mutex::default(),
            )),
            held: Arc::default(),
            card: None,
            phone: None,
            host: None,
        };
        pc.start();
        pc
    }

    /// Also used again after [`Pc::end`].
    fn start(&mut self) {
        fs::create_dir_all(self.dir.path().join("home")).unwrap();
        let held = self.held.clone();
        let card = self.card.clone();
        let system = card.is_some().then(|| self.dir.path().join("system"));
        let mounted = card.map(|out| {
            Arc::new(move |_: &Path| !out.load(Ordering::SeqCst)) as Mounted
        });
        let dir = if self.in_works {
            self.works().join("pinohub").join("local").join("sync")
        } else {
            self.dir.path().join("data").join("sync")
        };
        let phone_apps = self.phone.clone().map(|says| {
            Arc::new(move || {
                let (ready, outdated) = says.lock().unwrap().clone();
                let owned = |apps: Vec<&str>| apps.into_iter().map(str::to_owned).collect();
                PhoneApps {
                    ready: owned(ready),
                    outdated: owned(outdated),
                }
            }) as AskApps
        });
        self.host = Some(SyncHost::start(Options {
            dir,
            server: self.address.clone(),
            device: self.name.into(),
            tailnet_name: None,
            home: Some(self.dir.path().join("home")),
            private: vec![self.dir.path().join("data")],
            // Cycles only when the test asks
            triggers: Triggers::default(),
            quiet: Duration::ZERO,
            changed: Arc::new(|| {}),
            gate: Gate::new(move || *held.lock().unwrap()),
            mounted,
            after_sleep: false,
            system,
            works: Some(self.works()),
            phone_apps,
        }));
    }

    /// Returns what changes what its Android says of the apps.
    fn as_phone(&mut self, ready: &[&'static str], outdated: &[&'static str]) -> PhoneSays {
        let says = Arc::new(Mutex::new((ready.to_vec(), outdated.to_vec())));
        self.end();
        self.phone = Some(says.clone());
        self.start();
        says
    }

    fn works(&self) -> PathBuf {
        self.dir.path().join("home").join(".3pino-works")
    }

    /// Before a folder is added: its folders are on a card. Returns what takes the card out.
    fn with_card(&mut self) -> Arc<AtomicBool> {
        let out = Arc::new(AtomicBool::new(false));
        self.end();
        self.card = Some(out.clone());
        self.start();
        out
    }

    fn hold(&self, hold: Option<Hold>) {
        *self.held.lock().unwrap() = hold;
    }

    fn end(&mut self) {
        if let Some(host) = self.host.take() {
            host.stop();
        }
    }

    fn host(&self) -> &SyncHost {
        self.host.as_ref().unwrap()
    }

    fn root(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("home").join(name);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn folder(&self) -> FolderView {
        self.host().view().folders.remove(0)
    }

    fn until(&self, what: &str, done: impl Fn(&FolderView) -> bool) -> FolderView {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let view = self.folder();
            if done(&view) {
                return view;
            }
            assert!(Instant::now() < end, "{what}: {view:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn add(&self, root: &Path, path: &str) -> String {
        let check = self.host().check(text(root), path).expect("check");
        let if_empty = !check.exists && check.local_files > 0;
        assert!(self
            .host()
            .add(text(root), path, if_empty, None)
            .expect("add"));
        self.until("added", |f| f.state == State::UpToDate).id
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        self.end();
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn all_files(pc: &Pc, id: &str, change: &str) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut after = None;
    loop {
        let page = pc.host().change(id, change, after.as_deref()).unwrap();
        files.extend(page.files);
        after = page.next;
        if after.is_none() {
            return files;
        }
    }
}

fn compared(pc: &Pc, id: &str, file: &ChangedFile) -> Compare {
    let side = |content: &Option<Content>| {
        content.as_ref().map(|c| SideRef {
            hash: c.hash.clone(),
            size: c.size,
        })
    };
    pc.host()
        .compare(id, &file.path, side(&file.before), side(&file.after))
        .unwrap()
}

fn on_server(server: &Arc<dyn TestServer>, id: &str) -> Vec<(String, String)> {
    files_of(server.remote("observer").as_ref(), id)
}

fn files_of(remote: &dyn Remote, id: &str) -> Vec<(String, String)> {
    // The test server answers in small pages
    let mut changes = Vec::new();
    let mut query = ChangesQuery::default();
    loop {
        let response = remote.changes(id, &query).unwrap();
        changes.extend(response.changes);
        if !response.more {
            break;
        }
        query.since = response.next;
    }
    let mut files: Vec<_> = changes
        .into_iter()
        .filter(|e| e.kind == EntryKind::File)
        .map(|e| {
            let mut bytes = Vec::new();
            remote
                .download(id, &e.content.unwrap().hash, &mut bytes)
                .unwrap();
            (e.path, String::from_utf8(bytes).unwrap())
        })
        .collect();
    files.sort();
    files
}

/// Whether the file has this content now. While the engine replaces a file it is briefly not there.
fn holds(path: &Path, content: &str) -> bool {
    fs::read_to_string(path).is_ok_and(|found| found == content)
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_folder_is_added_synchronised_and_left() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    assert!(pc.host().view().folders.is_empty());
    assert_eq!(pc.host().server().state, "ok");

    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    fs::create_dir(root.join(".stfolder")).unwrap();
    let check = pc.host().check(text(&root), "notes").unwrap();
    assert!(!check.exists);
    assert_eq!((check.local_files, check.local_bytes), (1, 3));
    assert_eq!(check.tools, ["Syncthing"]);
    assert!(server.remote("observer").folders().unwrap().is_empty());
    assert!(!root.join(".pino-sync").exists());

    let id = pc.add(&root, "notes");
    let view = pc.folder();
    assert_eq!((view.name.as_str(), view.path.as_str()), ("notes", "notes"));
    assert_eq!(view.policy, Some(ConflictPolicy::Manual));
    assert!(view.last_synced_ms.is_some());
    assert_eq!(on_server(&server, &id), [("a.md".into(), "one".into())]);

    assert_eq!(
        pc.host().check(text(&root), "other").unwrap_err(),
        "他の同期フォルダと重なっています"
    );
    let other = pc.root("other");
    assert_eq!(
        pc.host().check(text(&other), "notes").unwrap_err(),
        "追加済みです"
    );
    assert_eq!(
        pc.host().check(text(&other), "notes/sub").unwrap_err(),
        "他の同期フォルダと重なっています"
    );

    pc.host().remove(&id).unwrap().join().unwrap();
    assert!(pc.host().view().folders.is_empty());
    assert!(!root.join(".pino-sync").join("folder.json").exists());
    assert_eq!(fs::read_to_string(root.join("a.md")).unwrap(), "one");
    assert_eq!(on_server(&server, &id), [("a.md".into(), "one".into())]);
}

/// What `3pino-works sync` asks is answered by the same host as the screen's calls, in the shapes the CLI reads.
#[test]
fn the_commands_are_answered_like_the_screen() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let ask = |request| super::cli::run(pc.host(), request).unwrap();
    let refused = |request| super::cli::run(pc.host(), request).unwrap_err();
    let strings = |value: &Value| -> Vec<String> { serde_json::from_value(value.clone()).unwrap() };

    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    let check = ask(Request::Check {
        root: text(&root).into(),
        path: "notes".into(),
        exclude: lines(&["*.bak", "this: big/"]),
    });
    assert_eq!(
        (&check["exists"], &check["localFiles"]),
        (&json!(false), &json!(1))
    );
    assert_eq!(check["here"], json!(["big/"]));
    assert!(strings(&check["all"]).contains(&"*.bak".into()));
    let added = ask(Request::Add {
        root: text(&root).into(),
        path: "notes".into(),
        all: Some(strings(&check["all"])),
        here: strings(&check["here"]),
        if_empty: true,
        choice: None,
    });
    assert_eq!(added, json!(true));
    let id = pc.until("added", |f| f.state == State::UpToDate).id;

    let listed = ask(Request::List { server: true });
    let folder = &listed["view"]["folders"][0];
    assert_eq!(
        (&folder["name"], &folder["state"], &folder["policy"]),
        (&json!("notes"), &json!("up_to_date"), &json!("manual"))
    );
    assert_eq!(
        listed["server"]["folders"][0]["devices"][0]["name"],
        "NucBox"
    );
    assert_eq!(ask(Request::List { server: false })["server"], Value::Null);

    let edit = |edit| Request::EditExcludes {
        id: id.clone(),
        edit,
    };
    let saved = ask(edit(ExcludeEdit::Add {
        lines: lines(&["photos/"]),
    }));
    assert!(strings(&saved["list"]).contains(&"photos/".into()));
    let gone = lines(&["photos/", "this: big/"]);
    let saved = ask(edit(ExcludeEdit::Remove {
        lines: gone.clone(),
    }));
    let list = strings(&saved["list"]);
    assert!(!list
        .iter()
        .any(|l| l.contains("photos/") || l.contains("big/")));
    assert_eq!(
        refused(edit(ExcludeEdit::Remove { lines: gone })),
        "no such line: photos/"
    );
    let reset = ask(edit(ExcludeEdit::Reset));
    assert!(!strings(&reset["list"]).contains(&"*.bak".into()));
    assert_eq!(ask(Request::Excluded { id: id.clone() })["files"], 0);

    // Answered when the cycle has ended. Aged: what follows is an entry of the history of its own
    server.age_history(&id, APPEND_SYNC_MS + 60_000);
    fs::write(root.join("b.md"), "two").unwrap();
    let view = ask(Request::Now {
        id: Some(id.clone()),
    });
    assert_eq!(view["folders"][0]["state"], "up_to_date");
    assert!(on_server(&server, &id).contains(&("b.md".into(), "two".into())));

    let history = ask(Request::History {
        id: id.clone(),
        before: None,
    });
    let change = history["changes"][0]["id"].as_str().unwrap().to_owned();
    let entry = ask(Request::Change {
        id: id.clone(),
        change: change.clone(),
        after: None,
    });
    let file = &entry["files"][0];
    assert_eq!(
        (&file["path"], &file["action"]),
        (&json!("b.md"), &json!("added"))
    );
    let after = Side {
        hash: file["after"]["hash"].as_str().unwrap().into(),
        size: file["after"]["size"].as_u64().unwrap(),
    };
    let compared = ask(Request::Compare {
        id: id.clone(),
        path: "b.md".into(),
        before: None,
        after: Some(after),
    });
    assert_eq!(
        compared,
        json!({ "kind": "text", "before": null, "after": "two" })
    );
    let counted = ask(Request::TakeBack {
        id: id.clone(),
        change,
        mode: RevertMode::Undo,
        path: None,
        preview: true,
    });
    assert_eq!(
        (&counted["reverted"], &counted["removed"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(ask(Request::Files { id: id.clone() })[0]["deleted"], false);
    let versions = ask(Request::Versions {
        id: id.clone(),
        path: "b.md".into(),
        before: None,
    });
    assert_eq!(versions["versions"][0]["current"], true);
    assert_eq!(ask(Request::Problems { id: id.clone() }), json!([]));
    assert_eq!(ask(Request::Conflicts { id: id.clone() }), json!([]));

    ask(Request::SetPolicy {
        id: id.clone(),
        policy: ConflictPolicy::Latest,
    });
    let paused = ask(Request::SetPaused {
        id: id.clone(),
        paused: true,
    });
    assert_eq!(paused["folders"][0]["paused"], true);
    assert_eq!(
        refused(Request::Now {
            id: Some(id.clone())
        }),
        "the folder is paused"
    );
    assert_eq!(
        refused(Request::Add {
            root: "notes".into(),
            path: "x".into(),
            all: None,
            here: vec![],
            if_empty: false,
            choice: None,
        }),
        "no such folder"
    );
    assert_eq!(
        refused(Request::Add {
            root: text(&root).into(),
            path: "notes".into(),
            all: None,
            here: vec![],
            if_empty: false,
            choice: None,
        }),
        "already added"
    );

    #[cfg(unix)]
    let endpoint = Endpoint::from_path(pc.dir.path().join("ipc").join("sync.sock"));
    #[cfg(windows)]
    let endpoint = Endpoint::from_pipe_name(format!(
        r"\\.\pipe\3pino-works-pinohub-sync-host-test-{}",
        std::process::id()
    ));
    let answered = tauri::async_runtime::block_on(async {
        let _listening = super::cli::serve(pc.host().clone(), endpoint.clone()).unwrap();
        pinohub_sync_ipc::call(&endpoint, &Request::Remove { id, all: false })
            .await
            .unwrap()
    });
    assert_eq!(answered, Response::Ok(Value::Null));
    assert!(pc.host().view().folders.is_empty());
}

#[test]
fn the_home_folder_and_pinohubs_own_are_refused() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let data = pc.dir.path().join("data");
    fs::create_dir_all(data.join("secrets")).unwrap();
    for root in [
        pc.dir.path().join("home"),
        pc.dir.path().to_path_buf(),
        data.join("secrets"),
    ] {
        assert_eq!(
            pc.host().check(text(&root), "x").unwrap_err(),
            "このフォルダは同期できません",
            "{}",
            root.display()
        );
    }
    let root = pc.root("notes");
    assert!(pc.host().check(text(&root), "a:b").is_err());
}

#[test]
fn a_second_pc_joins_and_a_conflict_is_chosen() {
    let server = HttpMemoryServer::start();
    let first = Pc::new("NucBox", &server.url());
    let second = Pc::new("MINI-S", &server.url());
    let a = first.root("notes");
    fs::write(a.join("a.md"), "one\ntwo\n").unwrap();
    let id = first.add(&a, "notes");

    let b = second.root("notes");
    let listed = second.host().server();
    assert_eq!(listed.folders[0].path, "notes");
    assert_eq!(listed.folders[0].devices[0].name, "NucBox");
    let check = second.host().check(text(&b), "notes").unwrap();
    assert!(check.exists);
    assert_eq!((check.local_files, check.remote_files), (0, 1));
    second.add(&b, "notes");
    assert_eq!(fs::read_to_string(b.join("a.md")).unwrap(), "one\ntwo\n");

    // Both edit while the other has not seen it
    fs::write(a.join("a.md"), "one\nNucBox\n").unwrap();
    fs::write(b.join("a.md"), "one\nMINI-S\n").unwrap();
    first.host().sync_now(None);
    eventually("sent", || on_server(&server, &id)[0].1 == "one\nNucBox\n");
    second.host().sync_now(None);
    let view = second.until("conflict", |f| f.conflicts == 1);
    assert_eq!(view.attention(), 1);
    eventually("received", || holds(&b.join("a.md"), "one\nNucBox\n"));

    let listed = second.host().conflicts(&id).unwrap();
    assert_eq!((listed.len(), listed[0].path.as_str()), (1, "a.md"));
    assert!(listed[0].who.this_device);
    let detail = second.host().conflict(&id, &listed[0].id).unwrap();
    assert_eq!(detail.kept.text.as_deref(), Some("one\nMINI-S\n"));
    let current = detail.current.as_ref().unwrap();
    assert_eq!(current.who.device, "NucBox");
    assert!(!current.who.this_device);
    assert_eq!(current.text.as_deref(), Some("one\nNucBox\n"));

    assert!(second
        .host()
        .resolve(&id, &listed[0].id, Choice::Conflict, None)
        .is_err());
    second
        .host()
        .resolve(&id, &listed[0].id, Choice::Conflict, detail.current_version)
        .unwrap();
    second.until("resolved", |f| f.conflicts == 0);
    eventually("chosen", || holds(&b.join("a.md"), "one\nMINI-S\n"));

    let history = second.host().changes(&id, None).unwrap();
    assert_eq!(history.next, None);
    let newest = &history.changes[0];
    assert_eq!(
        (newest.path.as_str(), newest.kind),
        ("a.md", ChangeKind::Resolve)
    );
    let chosen = second.host().change(&id, &newest.id, None).unwrap().files;
    assert_eq!(
        compared(&second, &id, &chosen[0]),
        Compare::Text {
            before: Some("one\nNucBox\n".into()),
            after: Some("one\nMINI-S\n".into()),
        }
    );

    let page = second.host().versions(&id, "a.md", None).unwrap();
    assert_eq!(page.next, None);
    let versions = page.versions;
    assert!(versions[0].current);
    let current = versions[0].version.clone();
    let first_version = versions.last().unwrap().version.clone();
    second
        .host()
        .restore(&id, "a.md", &first_version, Some(current))
        .unwrap();
    eventually("restored", || holds(&b.join("a.md"), "one\ntwo\n"));

    second
        .host()
        .set_policy(&id, ConflictPolicy::Latest)
        .unwrap();
    first.host().sync_now(None);
    first.until("policy", |f| f.policy == Some(ConflictPolicy::Latest));
}

#[test]
fn an_emptied_folder_waits_and_can_be_undone() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("work");
    for n in 0..40 {
        fs::write(root.join(format!("{n}.txt")), format!("{n}")).unwrap();
    }
    let id = pc.add(&root, "work");
    for n in 0..40 {
        fs::remove_file(root.join(format!("{n}.txt"))).unwrap();
    }
    pc.host().sync_now(None);
    let view = pc.until("asked", |f| f.state == State::Confirm);
    let confirm = view.confirm.clone().unwrap();
    assert_eq!((confirm.source, confirm.deleted), ("this", 40));
    assert_eq!(view.attention(), 1);
    assert_eq!(on_server(&server, &id).len(), 40);
    let files = pc.host().affected(&id, &confirm.token).unwrap();
    assert_eq!(files.len(), 40);
    assert!(files.iter().all(|f| f.deleted));
    assert!(pc.host().affected(&id, "not the one shown").is_err());

    assert!(pc.host().approve(&id, "not the one shown").is_err());
    pc.until("still asked", |f| f.state == State::Confirm);
    assert!(pc.host().revert(&id, &confirm.token).unwrap());
    pc.until("undone", |f| {
        f.state == State::UpToDate && f.confirm.is_none()
    });
    assert_eq!(fs::read_to_string(root.join("0.txt")).unwrap(), "0");
    assert_eq!(on_server(&server, &id).len(), 40);

    for n in 0..40 {
        fs::remove_file(root.join(format!("{n}.txt"))).unwrap();
    }
    pc.host().sync_now(None);
    let view = pc.until("asked again", |f| f.state == State::Confirm);
    pc.host()
        .approve(&id, &view.confirm.unwrap().token)
        .unwrap();
    eventually("applied", || on_server(&server, &id).is_empty());
    let history = pc.host().changes(&id, None).unwrap();
    assert_eq!(
        all_files(&pc, &id, &history.changes[0].id)
            .iter()
            .filter(|f| f.action == FileAction::Deleted)
            .count(),
        40
    );
}

#[test]
fn many_deletions_are_not_asked_about_and_are_taken_back_from_the_history() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("work");
    for n in 0..40 {
        fs::write(root.join(format!("{n}.txt")), format!("{n}")).unwrap();
    }
    let id = pc.add(&root, "work");
    // later than what is added to the entry of the files' own arrival
    server.age_history(&id, APPEND_SYNC_MS + 60_000);
    for n in 0..35 {
        fs::remove_file(root.join(format!("{n}.txt"))).unwrap();
    }
    pc.host().sync_now(None);
    eventually("sent", || on_server(&server, &id).len() == 5);
    // deleting is not asked about
    assert!(pc.folder().confirm.is_none());
    let change = pc.host().changes(&id, None).unwrap().changes.remove(0);
    assert_eq!(change.counts.deleted, 35);
    let change = change.id;
    let counted = pc
        .host()
        .revert_change(&id, &change, RevertMode::Undo, None, true)
        .unwrap();
    assert_eq!((counted.reverted, counted.skipped), (35, 0));
    assert_eq!(on_server(&server, &id).len(), 5);
    pc.host()
        .revert_change(&id, &change, RevertMode::Undo, None, false)
        .unwrap();
    assert_eq!(on_server(&server, &id).len(), 40);
    eventually("back", || holds(&root.join("0.txt"), "0"));
}

/// Also without the history of entries, the versions of every file are reached from the list of files.
#[test]
fn files_are_listed_by_their_last_change() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("work");
    fs::create_dir(root.join("dir")).unwrap();
    fs::write(root.join("dir/a.txt"), "a").unwrap();
    fs::write(root.join("b.txt"), "b").unwrap();
    let id = pc.add(&root, "work");
    fs::write(root.join("b.txt"), "b2").unwrap();
    fs::remove_dir_all(root.join("dir")).unwrap();
    pc.host().sync_now(None);
    eventually("sent", || on_server(&server, &id).len() == 1);

    let files = pc.host().listed_files(&id).unwrap();
    let listed: Vec<(&str, bool)> = files.iter().map(|f| (f.path.as_str(), f.deleted)).collect();
    // the deleted folder is not a file
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed.contains(&("b.txt", false)) && listed.contains(&("dir/a.txt", true)));
    assert!(files[0].at_ms >= files[1].at_ms);
}

#[test]
fn a_held_folder_says_so_and_goes_on_later() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("Pixel", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    let id = pc.add(&root, "notes");

    pc.hold(Some(Hold::Waiting));
    fs::write(root.join("b.md"), "two").unwrap();
    pc.host().sync_and_wait(None);
    assert_eq!(pc.folder().state, State::Waiting);
    assert_eq!(on_server(&server, &id).len(), 1);

    pc.hold(Some(Hold::NoAccess));
    pc.host().sync_and_wait(Some(&id));
    assert_eq!(pc.folder().state, State::NoAccess);
    assert_eq!(
        pc.host().check(text(&root), "other").unwrap_err(),
        "権限が必要"
    );

    pc.hold(None);
    pc.host().sync_and_wait(None);
    assert_eq!(pc.folder().state, State::UpToDate);
    assert_eq!(on_server(&server, &id).len(), 2);
}

#[test]
fn a_card_which_is_taken_out_is_a_folder_which_is_not_found() {
    let server = HttpMemoryServer::start();
    let mut pc = Pc::new("Pixel", &server.url());
    let out = pc.with_card();
    let root = pc.root("photos");
    fs::write(root.join("a.jpg"), "one").unwrap();
    let id = pc.add(&root, "photos");

    out.store(true, Ordering::SeqCst);
    fs::remove_file(root.join("a.jpg")).unwrap();
    pc.host().sync_and_wait(None);
    assert_eq!(pc.folder().state, State::LocalMissing);
    assert_eq!(on_server(&server, &id).len(), 1);

    fs::write(root.join("a.jpg"), "one").unwrap();
    out.store(false, Ordering::SeqCst);
    pc.host().sync_and_wait(None);
    assert_eq!(pc.folder().state, State::UpToDate);
}

#[test]
fn pause_and_a_restart_keep_the_folder() {
    let server = HttpMemoryServer::start();
    let mut pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    let id = pc.add(&root, "notes");

    pc.host().set_paused(&id, true).unwrap();
    fs::write(root.join("b.md"), "two").unwrap();
    pc.host().sync_now(None);
    pc.until("paused", |f| f.state == State::Paused);

    pc.end();
    pc.start();
    assert_eq!(pc.folder().state, State::Paused);
    assert_eq!(on_server(&server, &id).len(), 1);
    pc.host().set_paused(&id, false).unwrap();
    eventually("sent", || on_server(&server, &id).len() == 2);

    // Edited while Pinohub did not run: sent at the next start
    pc.until("idle", |f| f.state == State::UpToDate);
    pc.end();
    fs::write(root.join("c.md"), "three").unwrap();
    pc.start();
    eventually("sent at start", || on_server(&server, &id).len() == 3);

    pc.until("idle", |f| f.state == State::UpToDate);
    pc.host().quiesce(Duration::from_secs(5));
    fs::write(root.join("d.md"), "four").unwrap();
    pc.host().sync_now(None);
    pc.host().quiesce(Duration::from_secs(5));
    assert_eq!(on_server(&server, &id).len(), 3);
    pc.host().resume();
    eventually("resumed", || on_server(&server, &id).len() == 4);
}

#[test]
fn right_after_adding_differing_files_are_kept() {
    let server = HttpMemoryServer::start();
    let first = Pc::new("NucBox", &server.url());
    let theirs = first.root("work");
    for n in 0..40 {
        fs::write(theirs.join(format!("{n}.txt")), "shared").unwrap();
    }
    let id = first.add(&theirs, "work");

    let second = Pc::new("MINI-S", &server.url());
    let ours = second.root("work");
    for n in 0..40 {
        fs::write(ours.join(format!("{n}.txt")), "an old copy").unwrap();
    }
    let check = second.host().check(text(&ours), "work").unwrap();
    assert_eq!((check.different, check.different_paths.len()), (40, 40));
    assert!(second.host().add(text(&ours), "work", false, None).unwrap());
    second.until("added", |f| f.state == State::UpToDate && f.conflicts == 40);
    let shared = on_server(&server, &id);
    assert!(shared.iter().all(|(_, content)| content == "shared"));
    assert!(holds(&ours.join("0.txt"), "shared"));
}

#[test]
fn older_versions_are_read_in_pages() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "x").unwrap();
    let id = pc.add(&root, "notes");
    for n in 2..=12 {
        let content = "x".repeat(n);
        fs::write(root.join("a.md"), &content).unwrap();
        pc.host().sync_now(None);
        eventually("sent", || {
            on_server(&server, &id) == [("a.md".to_owned(), content.clone())]
        });
    }
    let newest = pc.host().versions(&id, "a.md", None).unwrap();
    assert_eq!(newest.versions.len(), 10);
    assert!(newest.versions[0].current);
    let older = pc
        .host()
        .versions(&id, "a.md", newest.next.as_deref())
        .unwrap();
    assert_eq!((older.versions.len(), older.next), (2, None));
}

#[test]
fn a_lost_list_of_folders_takes_the_folder_back() {
    let server = HttpMemoryServer::start();
    let mut pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    let id = pc.add(&root, "notes");
    pc.end();
    fs::remove_file(pc.dir.path().join("data/sync/folders.json")).unwrap();
    fs::remove_file(root.join("a.md")).unwrap();
    pc.start();
    assert!(pc.host().view().folders.is_empty());

    assert_eq!(pc.add(&root, "notes"), id);
    eventually("received", || root.join("a.md").exists());
    assert_eq!(on_server(&server, &id).len(), 1);
}

#[test]
fn a_missing_folder_and_another_server_are_said() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    let id = pc.add(&root, "notes");

    let away = root.with_file_name("away");
    fs::rename(&root, &away).unwrap();
    pc.host().sync_now(None);
    let view = pc.until("missing", |f| f.state == State::LocalMissing);
    assert_eq!(view.attention(), 1);
    assert_eq!(on_server(&server, &id).len(), 1);
    fs::rename(&away, &root).unwrap();
    pc.host().sync_now(None);
    pc.until("back", |f| f.state == State::UpToDate);

    let other = HttpMemoryServer::start();
    *lock(&pc.address.0) = other.url();
    pc.host().sync_now(None);
    pc.until("another server", |f| f.state == State::ServerChanged);
    assert_eq!(fs::read_to_string(root.join("a.md")).unwrap(), "one");

    *lock(&pc.address.0) = "http://127.0.0.1:1".into();
    pc.host().sync_now(None);
    pc.until("no connection", |f| f.state == State::Offline);
    assert_eq!(pc.host().server().state, "offline");

    *lock(&pc.address.0) = String::new();
    assert_eq!(pc.folder().state, State::NoServer);
    assert_eq!(pc.host().server().state, "unset");
}

/// A server of an earlier version: every request of the sync is 404 with no body.
fn old_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || {
                let mut stream = stream;
                let mut bytes = [0u8; 4096];
                while stream.read(&mut bytes).is_ok_and(|n| n > 0) {
                    let answer =
                        "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                    if stream.write_all(answer.as_bytes()).is_err() {
                        break;
                    }
                }
            });
        }
    });
    url
}

#[test]
fn a_server_without_sync_is_said_and_nothing_is_added() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    pc.add(&root, "notes");

    *lock(&pc.address.0) = old_server();
    assert_eq!(pc.host().server().state, "unsupported");
    assert_eq!(
        pc.host().share_entries("").unwrap_err(),
        "サーバーが未対応です"
    );
    pc.host().sync_now(None);
    pc.until("unsupported", |f| f.state == State::Unsupported);
    assert_eq!(fs::read_to_string(root.join("a.md")).unwrap(), "one");
    let other = pc.root("other");
    assert_eq!(
        pc.host()
            .add(text(&other), "other", true, None)
            .unwrap_err(),
        "サーバーが未対応です"
    );
    assert!(!other.join(".pino-sync").exists());
}

#[test]
fn files_which_were_not_shown_are_shown_before_a_folder_is_added() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "here").unwrap();
    let check = pc.host().check(text(&root), "shared").unwrap();
    assert!(!check.exists);

    let other = Pc::new("MINI-S", &server.url());
    let theirs = other.root("shared");
    fs::write(theirs.join("a.md"), "there").unwrap();
    other.add(&theirs, "shared");

    assert!(!pc.host().add(text(&root), "shared", true, None).unwrap());
    assert!(pc.host().view().folders.is_empty());
    assert!(!root.join(".pino-sync").exists());
    let check = pc.host().check(text(&root), "shared").unwrap();
    assert!(check.exists);
    assert!(check.remote_known);
    assert_eq!(
        (check.local_files, check.remote_files, check.different),
        (1, 1, 1)
    );
    assert_eq!(check.different_paths, ["a.md"]);
    assert_eq!((check.local_only, check.remote_only), (0, 0));
    assert_eq!(check.policy, Some(ConflictPolicy::Manual));
    pc.host().cancel_add();
    assert_eq!(server.remote("observer").folders().unwrap().len(), 1);
}

fn registered(server: &Arc<dyn TestServer>) -> Vec<String> {
    let folders = server.remote("observer").folders().unwrap();
    folders.into_iter().map(|f| f.path).collect()
}

#[test]
fn what_was_registered_and_not_added_is_taken_back() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    // The state cannot be made: adding fails after the folder was registered
    let blocked = pc.dir.path().join("data/sync/state");
    fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    fs::write(&blocked, "").unwrap();
    assert!(pc.host().add(text(&root), "first", true, None).is_err());
    assert_eq!(registered(&server), ["first"]);
    assert!(!root.join(".pino-sync").join("folder.json").exists());
    fs::remove_file(&blocked).unwrap();

    assert!(pc.host().add(text(&root), "second", true, None).unwrap());
    assert_eq!(registered(&server), ["second"]);
    pc.host().cancel_add();
    assert_eq!(registered(&server), ["second"]);
}

#[test]
fn switching_off_or_removing_during_a_cycle_is_said() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    let id = pc.add(&root, "notes");

    // The server does not answer: the cycle runs on. Waits until it asks, so that it has begun.
    let cycle_waits = || {
        let asked = pc.address.2.load(Ordering::SeqCst);
        pc.host().sync_now(None);
        eventually("asking", || pc.address.2.load(Ordering::SeqCst) > asked);
    };
    let closed = lock(&pc.address.1);
    cycle_waits();
    pc.host().set_paused(&id, true).unwrap();
    assert_eq!(pc.folder().state, State::Pausing);
    drop(closed);
    pc.until("paused", |f| f.state == State::Paused);

    pc.host().set_paused(&id, false).unwrap();
    pc.until("resumed", |f| f.state == State::UpToDate);
    let closed = lock(&pc.address.1);
    cycle_waits();
    let removal = pc.host().remove(&id).unwrap();
    assert_eq!(pc.folder().state, State::Pausing);
    drop(closed);
    removal.join().unwrap();
    assert!(pc.host().view().folders.is_empty());
}

#[test]
fn an_undo_which_is_not_complete_is_said_until_it_is() {
    let server = HttpMemoryServer::start();
    let mut pc = Pc::new("NucBox", &server.url());
    let root = pc.root("work");
    for n in 0..40 {
        fs::write(root.join(format!("{n}.txt")), format!("{n}")).unwrap();
    }
    let id = pc.add(&root, "work");
    for n in 0..40 {
        fs::remove_file(root.join(format!("{n}.txt"))).unwrap();
    }
    pc.host().sync_now(None);
    let confirm = pc.until("asked", |f| f.state == State::Confirm).confirm;

    // No connection when 「元に戻す」 is pressed
    *lock(&pc.address.0) = "http://127.0.0.1:1".into();
    assert!(!pc.host().revert(&id, &confirm.unwrap().token).unwrap());
    assert_eq!(pc.folder().state, State::Reverting);
    assert!(!root.join("0.txt").exists());
    pc.end();
    pc.start();
    pc.until("after a restart", |f| f.state == State::Reverting);

    *lock(&pc.address.0) = server.url();
    pc.host().sync_now(None);
    pc.until("complete", |f| f.state == State::UpToDate);
    assert_eq!(fs::read_to_string(root.join("0.txt")).unwrap(), "0");
}

#[test]
fn an_entry_of_the_history_lists_every_file() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("many");
    for n in 0..230 {
        fs::write(root.join(format!("{n}.txt")), format!("{n}")).unwrap();
    }
    let id = pc.add(&root, "many");
    let history = pc.host().changes(&id, None).unwrap();
    assert_eq!(history.changes[0].files, 230);
    assert_eq!(all_files(&pc, &id, &history.changes[0].id).len(), 230);
}

fn lines(list: &[&str]) -> Vec<String> {
    list.iter().map(|l| (*l).to_owned()).collect()
}

fn with_own(pc: &Pc, own: &[&str]) -> Vec<String> {
    let mut list = pc.host().excludes(None, None).unwrap().list;
    list.push("this:".into());
    list.extend(own.iter().map(|l| format!("  {l}")));
    list
}

fn own(here: &[&str]) -> Chosen {
    Chosen {
        all: None,
        here: lines(here),
    }
}

fn shared_list(server: &Arc<dyn TestServer>, id: &str) -> Vec<String> {
    let folders = server.remote("observer").folders().unwrap();
    let folder = folders.into_iter().find(|f| f.id == id).unwrap();
    folder.settings.ignore.unwrap_or_default()
}

fn write_shared_list(server: &Arc<dyn TestServer>, id: &str, list: &[&str]) {
    let remote = server.remote("observer");
    let folders = remote.folders().unwrap();
    let folder = folders.into_iter().find(|f| f.id == id).unwrap();
    let request = UpdateFolder {
        settings: FolderSettings {
            ignore: Some(lines(list)),
            ..folder.settings
        },
        base: None,
    };
    remote.update_folder(id, &request).unwrap();
}

#[test]
fn what_this_device_leaves_out_by_itself_stays_on_it() {
    let server = Arc::new(HttpMemoryServer::new());
    let tested: Arc<dyn TestServer> = server.clone();
    let mut pc = Pc::new("NucBox", &tested.url());
    let root = pc.root("work");
    fs::create_dir_all(root.join("private")).unwrap();
    fs::write(root.join("private").join("a.txt"), "only here").unwrap();
    fs::write(root.join("a.md"), "a").unwrap();
    assert!(pc
        .host()
        .add_with(text(&root), "work", true, None, own(&["/private/"]))
        .unwrap());
    let id = pc.until("added", |f| f.state == State::UpToDate).id;
    let sent = [("a.md".to_owned(), "a".to_owned())];
    let kept_here = |pc: &Pc, what: &str| {
        pc.host().sync_and_wait(None);
        assert_eq!(on_server(&tested, &id), sent, "{what}");
        let list = pc.host().excludes(Some(&id), None).unwrap().list;
        assert_eq!(&list[list.len() - 2..], ["this:", "  /private/"], "{what}");
    };
    kept_here(&pc, "added");
    assert!(!shared_list(&tested, &id).contains(&"/private/".into()));

    // no name, a name, and another one (the OS's Tailscale stops and the core carries the PC)
    for name in ["kaz-win10", "pinohub-kaz-win10"] {
        pc.host()
            .set_device_names("NucBox".into(), Some(name.into()));
        kept_here(&pc, name);
    }
    write_shared_list(&tested, &id, &[]);
    kept_here(&pc, "emptied");

    // lines of a name written by hand hold under the name with and without `pinohub-`
    fs::create_dir_all(root.join("video")).unwrap();
    fs::write(root.join("video").join("v.mp4"), "v").unwrap();
    write_shared_list(&tested, &id, &["@kaz-win10: /video/"]);
    kept_here(&pc, "by name");
    pc.end();
    pc.start();
    kept_here(&pc, "started");
    pc.host()
        .set_device_names("NucBox".into(), Some("kaz-win10".into()));
    kept_here(&pc, "the name without it");

    // taken out by the person here: it is sent then
    let lists = pc.host().excludes(Some(&id), None).unwrap();
    let next = lines(&["/video/"]);
    pc.host().set_excludes(&id, &next, &lists.list).unwrap();
    eventually("sent", || {
        on_server(&tested, &id)
            .iter()
            .any(|(path, _)| path == "private/a.txt")
    });
}

/// Saves on a thread of its own, with `before` run ahead of each of its requests, by their number.
fn saving(
    pc: &Pc,
    id: &str,
    list: Vec<String>,
    base: Vec<String>,
    before: impl Fn(usize) + Send + Sync + 'static,
) -> thread::JoinHandle<Result<(), String>> {
    failing(pc, id, list, base, move |request| {
        before(request);
        Ok(())
    })
}

/// [`saving`], with no request sent for which `before` has an error.
fn failing(
    pc: &Pc,
    id: &str,
    list: Vec<String>,
    base: Vec<String>,
    before: impl Fn(usize) -> Result<(), String> + Send + Sync + 'static,
) -> thread::JoinHandle<Result<(), String>> {
    const NAME: &str = "saving";
    let requests = AtomicUsize::new(0);
    *lock(&pc.address.4) = Some(Arc::new(move || {
        if thread::current().name() != Some(NAME) {
            return Ok(());
        }
        before(requests.fetch_add(1, Ordering::SeqCst))
    }));
    let (host, id) = (pc.host().clone(), id.to_owned());
    thread::Builder::new()
        .name(NAME.into())
        .spawn(move || host.set_excludes(&id, &list, &base))
        .unwrap()
}

/// `shown` with a line for all devices and one for this one.
fn with_lines(shown: &[String], all: &str, here: &str) -> Vec<String> {
    let mut list = lines(&[all]);
    list.extend_from_slice(shown);
    list.extend(lines(&["this:", &format!("  {here}")]));
    list
}

/// A save ends the running cycle, and another one goes on which leaves out the lines from before it and those of it.
/// When that one has ended before the save fails, what the first was to send must not wait for the next trigger.
#[test]
fn a_save_which_does_not_go_through_loses_no_cycle() {
    let server = Arc::new(HttpMemoryServer::new());
    let tested: Arc<dyn TestServer> = server.clone();
    let pc = Pc::new("NucBox", &tested.url());
    let root = pc.root("work");
    fs::write(root.join("a.md"), "a").unwrap();
    let id = pc.add(&root, "work");
    fs::write(root.join("b.md"), "b").unwrap();
    let shown = pc.host().excludes(Some(&id), None).unwrap().list;
    // by another device: the save which follows is refused
    write_shared_list(&tested, &id, &["*.bak"]);

    // the cycle which is to send b.md waits before it reads anything
    let gate = pc.held.clone();
    let closed = gate.lock().unwrap();
    pc.host().sync_now(None);
    let (host, folder) = (pc.host().clone(), id.clone());
    let next = with_lines(&shown, "*.old", "/b.md");
    let saved = saving(&pc, &id, next, shown, move |request| {
        // the list is about to be written: answered once the cycle which went on has ended
        if request == 1 {
            let _ = host.affected(&folder, "");
        }
    });
    eventually("asked to end", || pc.host().interrupting(&id));
    drop(closed);
    assert_eq!(
        saved.join().unwrap().unwrap_err(),
        "他のデバイスで指定が変わりました"
    );

    eventually("sent", || {
        on_server(&tested, &id)
            .iter()
            .any(|(path, _)| path == "b.md")
    });
}

/// A save waits for the running cycle of its folder, which can take hours: the other folders do not wait with it.
#[test]
fn a_save_of_one_folder_does_not_hold_up_another() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let add = |name: &str| {
        let root = pc.root(name);
        fs::write(root.join("a.md"), "a").unwrap();
        pc.add(&root, name);
        // what it returns is the first folder's
        let folders = pc.host().view().folders.into_iter();
        folders
            .filter(|f| f.name == name)
            .map(|f| f.id)
            .collect::<String>()
    };
    let (one, two) = (add("one"), add("two"));
    assert!(!two.is_empty() && two != one);
    let shown = pc.host().excludes(Some(&one), None).unwrap().list;

    let gate = Arc::new(Mutex::new(()));
    let closed = lock(&gate);
    let writing = Arc::new(AtomicBool::new(false));
    let (held, reached) = (gate.clone(), writing.clone());
    let next = with_lines(&shown, "*.old", "/old/");
    let first = saving(&pc, &one, next, shown, move |request| {
        if request == 1 {
            reached.store(true, Ordering::SeqCst);
            drop(lock(&held));
        }
    });
    eventually("writing", || writing.load(Ordering::SeqCst));

    let shown = pc.host().excludes(Some(&two), None).unwrap().list;
    let mut next = shown.clone();
    next.extend(lines(&["this:", "  /own/"]));
    let (host, id) = (pc.host().clone(), two.clone());
    let second = thread::spawn(move || host.set_excludes(&id, &next, &shown));
    eventually("saved", || second.is_finished());
    second.join().unwrap().unwrap();

    drop(closed);
    first.join().unwrap().unwrap();
}

#[test]
fn two_saves_at_once_keep_the_lines_of_the_one_which_went_through() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("work");
    fs::write(root.join("a.md"), "a").unwrap();
    let id = pc.add(&root, "work");
    let shown = pc.host().excludes(Some(&id), None).unwrap().list;

    // The second is made from the same screen while the first is about to write the list
    let second = Arc::new(Mutex::new(None));
    let (host, folder, base) = (pc.host().clone(), id.clone(), shown.clone());
    let (next, started) = (with_lines(&shown, "*.two", "/two/"), second.clone());
    let first = saving(
        &pc,
        &id,
        with_lines(&shown, "*.one", "/one/"),
        shown,
        move |request| {
            if request != 1 {
                return;
            }
            let (host, folder) = (host.clone(), folder.clone());
            let (next, base) = (next.clone(), base.clone());
            let other = thread::spawn(move || host.set_excludes(&folder, &next, &base));
            // It gets as far as it can: it ends here unless it waits for the first
            for _ in 0..100 {
                if other.is_finished() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            *lock(&started) = Some(other);
        },
    );
    let first = first.join().unwrap();
    let second = lock(&second).take().unwrap().join().unwrap();

    assert_ne!(first.is_ok(), second.is_ok(), "{first:?} {second:?}");
    let through = if first.is_ok() { "  /one/" } else { "  /two/" };
    let list = pc.host().excludes(Some(&id), None).unwrap().list;
    assert_eq!(&list[list.len() - 2..], ["this:", through]);
}

/// A folder whose list for all devices leaves `video/` out, with a file there, and `/own/` for this device: the list
/// as the screen has it, and the one which moves `/video/` to this device in the place of `/own/`.
fn about_to_move_a_line(pc: &Pc) -> (String, Vec<String>, Vec<String>) {
    let root = pc.root("work");
    fs::write(root.join("a.md"), "a").unwrap();
    let id = pc.add(&root, "work");
    let defaults = pc.host().excludes(Some(&id), None).unwrap().list;
    let list = |all: &[&str], here: &str| {
        let mut list = defaults.clone();
        list.extend(lines(all));
        list.extend(lines(&["this:", here]));
        list
    };
    let shown = list(&["/video/"], "  /own/");
    pc.host().set_excludes(&id, &shown, &defaults).unwrap();
    fs::create_dir_all(root.join("video")).unwrap();
    fs::write(root.join("video").join("a.mp4"), "v").unwrap();
    (id, shown, list(&[], "  /video/"))
}

/// What the server does with `list` before its answer is lost: it writes it, or not.
fn at_the_server(
    server: &Arc<dyn TestServer>,
    id: &str,
    list: &[String],
    written: bool,
) -> impl Fn() + Send + Sync + 'static {
    let (server, id, all) = (server.clone(), id.to_owned(), tree::parted(list).0);
    move || {
        if written {
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            write_shared_list(&server, &id, &all);
        }
    }
}

/// This device's own lines, as the screen has them.
fn here_of(pc: &Pc, id: &str) -> Vec<String> {
    tree::parted(&pc.host().excludes(Some(id), None).unwrap().list).1
}

fn assert_video_not_sent(pc: &Pc, server: &Arc<dyn TestServer>, id: &str) {
    pc.host().sync_and_wait(Some(id));
    let sent = on_server(server, id);
    assert!(
        sent.iter().all(|(path, _)| path != "video/a.mp4"),
        "{sent:?}"
    );
}

/// The server may have written a list although its answer does not arrive. Taking this device's lines back then
/// leaves a line which moved to them in neither list, and what it names is sent.
#[test]
fn a_save_whose_answer_is_lost_goes_by_the_list_which_the_server_has() {
    for written in [true, false] {
        let server = Arc::new(HttpMemoryServer::new());
        let tested: Arc<dyn TestServer> = server.clone();
        let pc = Pc::new("NucBox", &tested.url());
        let (id, shown, moved) = about_to_move_a_line(&pc);
        let write = at_the_server(&tested, &id, &moved, written);
        let saved = failing(&pc, &id, moved, shown, move |request| {
            if request != 1 {
                return Ok(());
            }
            write();
            Err("lost".into())
        });

        let expected = match written {
            true => Ok(()),
            false => Err("サーバーに接続できません".to_owned()),
        };
        assert_eq!(saved.join().unwrap(), expected);
        let here = if written { "/video/" } else { "/own/" };
        assert_eq!(here_of(&pc, &id), [here]);
        assert_video_not_sent(&pc, &tested, &id);
    }
}

#[test]
fn a_save_which_cannot_be_looked_up_leaves_out_both_until_it_can() {
    for written in [true, false] {
        let server = Arc::new(HttpMemoryServer::new());
        let tested: Arc<dyn TestServer> = server.clone();
        let pc = Pc::new("NucBox", &tested.url());
        let (id, shown, moved) = about_to_move_a_line(&pc);
        let write = at_the_server(&tested, &id, &moved, written);
        let address = pc.address.clone();
        let saved = failing(&pc, &id, moved, shown, move |request| {
            if request != 1 {
                return Ok(());
            }
            // the server is not reached from here on
            lock(&address.0).clear();
            write();
            Err("lost".into())
        });

        assert_eq!(
            saved.join().unwrap().unwrap_err(),
            "サーバーに接続できないため、保存できたか確認できません"
        );
        assert_eq!(here_of(&pc, &id), ["/own/", "/video/"]);
        assert!(pc.folder().unconfirmed);
        let both = pc.host().excludes(Some(&id), None).unwrap().list;
        assert_eq!(
            pc.host().set_excludes(&id, &both, &both).unwrap_err(),
            "サーバーに接続できないため、前の保存を確認できません"
        );

        *lock(&pc.address.0) = tested.url();
        if written {
            // looked up after a cycle
            pc.host().sync_now(None);
            eventually("confirmed", || !pc.folder().unconfirmed);
        }
        // and, without one, once the screen is opened
        let here = if written { "/video/" } else { "/own/" };
        eventually("the lines", || here_of(&pc, &id) == [here]);
        assert!(!pc.folder().unconfirmed);
        assert_video_not_sent(&pc, &tested, &id);
    }
}

#[test]
fn a_save_which_was_not_looked_up_is_after_a_restart() {
    let server = Arc::new(HttpMemoryServer::new());
    let tested: Arc<dyn TestServer> = server.clone();
    let mut pc = Pc::new("NucBox", &tested.url());
    let (id, shown, moved) = about_to_move_a_line(&pc);
    let write = at_the_server(&tested, &id, &moved, true);
    let address = pc.address.clone();
    let saved = failing(&pc, &id, moved, shown, move |request| {
        if request != 1 {
            return Ok(());
        }
        lock(&address.0).clear();
        write();
        Err("lost".into())
    });
    assert!(saved.join().unwrap().is_err());

    pc.end();
    *lock(&pc.address.0) = tested.url();
    pc.start();
    eventually("confirmed", || !pc.folder().unconfirmed);
    eventually("the lines", || here_of(&pc, &id) == ["/video/"]);
    assert_video_not_sent(&pc, &tested, &id);
}

#[test]
fn a_save_from_a_screen_of_before_another_takes_no_line_of_this_device_away() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("work");
    fs::write(root.join("a.md"), "a").unwrap();
    let id = pc.add(&root, "work");
    let shown = pc.host().excludes(Some(&id), None).unwrap().list;
    let with = |here: &str| {
        let mut list = shown.clone();
        list.extend(lines(&["this:", here]));
        list
    };
    pc.host()
        .set_excludes(&id, &with("  /one/"), &shown)
        .unwrap();
    assert_eq!(
        pc.host()
            .set_excludes(&id, &with("  /two/"), &shown)
            .unwrap_err(),
        "このデバイスの指定が変わりました"
    );
    assert_eq!(here_of(&pc, &id), ["/one/"]);

    // lines of `this:` which something else wrote into the folder's list do not make the screen's look stale
    write_shared_list(&server, &id, &["this:", "  /hand/"]);
    let shown = pc.host().excludes(Some(&id), None).unwrap().list;
    let mut next = shown.clone();
    next.push("  /two/".into());
    pc.host().set_excludes(&id, &next, &shown).unwrap();
    assert_eq!(here_of(&pc, &id), ["/one/", "/two/"]);
}

#[test]
fn what_is_left_out_is_chosen_from_the_files_and_deletes_nothing() {
    let server = Arc::new(HttpMemoryServer::new());
    let tested: Arc<dyn TestServer> = server.clone();
    let pc = Pc::new("NucBox", &tested.url());
    let root = pc.root("work");
    fs::create_dir_all(root.join("video")).unwrap();
    fs::write(root.join("video").join("a.mp4"), "v").unwrap();
    fs::write(root.join("a.md"), "a").unwrap();

    let defaults = pc.host().excludes(None, None).unwrap().list;
    let chosen = own(&["/video/"]);
    let shown = pc.host().excludes(None, Some(chosen.clone())).unwrap().list;
    assert_eq!(shown, with_own(&pc, &["/video/"]));
    assert_eq!(pc.host().parted(&shown, &defaults).unwrap(), chosen);
    let check = pc.host().check_with(text(&root), "work", &chosen).unwrap();
    assert_eq!((check.local_files, check.excluded), (1, 1));
    assert!(pc
        .host()
        .add_with(text(&root), "work", true, None, chosen)
        .unwrap());
    let id = pc.until("added", |f| f.state == State::UpToDate).id;
    assert_eq!(
        on_server(&tested, &id),
        [("a.md".to_owned(), "a".to_owned())]
    );

    assert_eq!(pc.host().excluded(&id).unwrap().files, 1);
    let lists = pc.host().excludes(Some(&id), None).unwrap();
    assert_eq!(lists.list, with_own(&pc, &["/video/"]));
    assert_eq!(lists.defaults, lists.list);
    let open = ["video".to_owned()];
    let tree = pc
        .host()
        .tree(Some(&id), None, &lists.list, "this", &open, true)
        .unwrap();
    let shown: Vec<Vec<(&str, bool)>> = tree
        .levels
        .iter()
        .map(|l| {
            l.rows
                .iter()
                .map(|r| (r.name.as_str(), r.excluded))
                .collect()
        })
        .collect();
    assert_eq!(
        shown,
        [
            vec![("video", true), ("a.md", false)],
            vec![("a.mp4", true)]
        ]
    );

    let turned = turn(&lists.list, "this", "a.md", false, false).unwrap();
    assert_eq!(turned, with_own(&pc, &["/video/", "/a.md"]));
    assert_eq!(
        turn(&turned, "this", "a.md", false, true).unwrap(),
        lists.list
    );
    assert!(mistakes(&turned).is_empty());
    assert_eq!(mistakes(&lines(&["not this: a"])).len(), 1);

    // The other way round: what was left out here is sent, and what all devices leave out now stays everywhere
    let mut next = defaults.clone();
    next.push("/a.md".into());
    pc.host().set_excludes(&id, &next, &lists.list).unwrap();
    assert_eq!(pc.host().excludes(Some(&id), None).unwrap().list, next);
    let mut stale = lists.list.clone();
    stale.insert(0, "*.bak".into());
    assert!(pc.host().set_excludes(&id, &stale, &lists.list).is_err());
    assert_eq!(pc.host().excludes(Some(&id), None).unwrap().list, next);
    eventually("sent", || {
        on_server(&tested, &id)
            .iter()
            .any(|(path, _)| path == "video/a.mp4")
    });
    fs::write(root.join("a.md"), "changed here only").unwrap();
    pc.host().sync_now(None);
    pc.until("nothing to send", |f| f.state == State::UpToDate);
    assert!(holds(&root.join("a.md"), "changed here only"));
}

#[test]
fn a_change_is_shown_as_far_as_it_can_be() {
    let server = HttpMemoryServer::start();
    let pc = Pc::new("NucBox", &server.url());
    let root = pc.root("mix");
    fs::write(root.join("a.png"), b"\x89PNG\0").unwrap();
    fs::write(root.join("b.bin"), b"\0\x01").unwrap();
    fs::write(root.join("c.md"), "c\n").unwrap();
    let id = pc.add(&root, "mix");
    let history = pc.host().changes(&id, None).unwrap();
    let detail = pc.host().change(&id, &history.changes[0].id, None);
    let files = detail.unwrap().files;
    let shown = |name: &str| {
        let file = files.iter().find(|f| f.path == name).unwrap();
        compared(&pc, &id, file)
    };
    assert_eq!(
        shown("a.png"),
        Compare::Image {
            before: None,
            after: Some("data:image/png;base64,iVBORwA=".into()),
        }
    );
    assert_eq!(shown("b.bin"), Compare::Other);
    assert_eq!(
        shown("c.md"),
        Compare::Text {
            before: None,
            after: Some("c\n".into()),
        }
    );
}

#[test]
fn a_list_of_folders_which_cannot_be_read_is_not_written_over() {
    let server = HttpMemoryServer::start();
    let mut pc = Pc::new("NucBox", &server.url());
    let root = pc.root("notes");
    fs::write(root.join("a.md"), "one").unwrap();
    pc.add(&root, "notes");
    pc.end();

    // In its place something which cannot be read as a file
    let list = pc.dir.path().join("data/sync/folders.json");
    let kept = list.with_extension("kept");
    fs::rename(&list, &kept).unwrap();
    fs::create_dir(&list).unwrap();
    pc.start();
    let view = pc.host().view();
    assert!(view.unreadable && view.folders.is_empty());
    let other = pc.root("other");
    assert_eq!(
        pc.host()
            .add(text(&other), "other", true, None)
            .unwrap_err(),
        "同期の設定を読み込めません"
    );

    fs::remove_dir(&list).unwrap();
    fs::rename(&kept, &list).unwrap();
    assert!(!pc.host().view().unreadable);
    pc.until("back", |f| f.state == State::UpToDate);
}

#[test]
fn pinohubs_own_folders_and_what_is_around_them_are_refused() {
    let server = HttpMemoryServer::start();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let layout = crate::data::layout_under(&home);
    let private = private_dirs(&layout, Some(&home));
    let host = SyncHost::start(Options {
        dir: layout.sync_dir(),
        server: Arc::new(Address(
            Mutex::new(server.url()),
            Mutex::default(),
            AtomicUsize::default(),
            "NucBox",
            Mutex::default(),
        )),
        device: "NucBox".into(),
        tailnet_name: None,
        home: Some(home.clone()),
        private,
        triggers: Triggers::default(),
        quiet: Duration::ZERO,
        changed: Arc::new(|| {}),
        gate: Gate::default(),
        mounted: None,
        after_sleep: false,
        system: None,
        works: None,
        phone_apps: None,
    });
    // The unified folder, the old ones (the tailnet's keys were there) and a folder which holds them
    for refused in [
        "works/pinohub",
        "works",
        "config",
        "cache",
        "local-data",
        "config/sub",
    ] {
        let folder = home.join(refused);
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(
            host.check(text(&folder), "notes").unwrap_err(),
            "このフォルダは同期できません",
            "{refused}"
        );
    }
    let folder = home.join("notes");
    fs::create_dir_all(&folder).unwrap();
    host.check(text(&folder), "notes").unwrap();
}

#[test]
fn a_download_makes_its_folder_and_takes_the_chosen_side() {
    let server = HttpMemoryServer::start();
    let first = Pc::new("NucBox", &server.url());
    let a = first.root("notes");
    fs::write(a.join("a.md"), "there").unwrap();
    fs::write(a.join("b.md"), "only there").unwrap();
    let id = first.add(&a, "notes");

    let second = Pc::new("MINI-S", &server.url());
    let home = second.dir.path().join("home");
    let missing = home.join("Documents").join("notes");
    let check = second.host().check(text(&missing), "notes").unwrap();
    assert!(check.exists && !missing.exists());
    assert_eq!(
        (
            check.local_files,
            check.remote_only,
            check.remote_only_bytes
        ),
        (0, 2, 15)
    );
    assert_eq!(
        second
            .host()
            .add(text(&missing), "new", false, None)
            .unwrap_err(),
        "フォルダがありません"
    );
    assert!(!missing.exists());
    second.add(&missing, "notes");
    eventually("downloaded", || holds(&missing.join("a.md"), "there"));

    let third = Pc::new("dynabook", &server.url());
    let c = third.root("notes");
    fs::write(c.join("a.md"), "here").unwrap();
    let check = third.host().check(text(&c), "notes").unwrap();
    assert_eq!(
        (check.different, check.remote_only, check.local_only),
        (1, 1, 0)
    );
    assert!(third
        .host()
        .add(text(&c), "notes", false, Some(JoinChoice::Upload))
        .unwrap());
    third.until("added", |f| f.state == State::UpToDate);
    eventually("sent", || on_server(&server, &id)[0].1 == "here");
    assert_eq!(fs::read_to_string(c.join("a.md")).unwrap(), "here");
    assert!(third.folder().conflicts == 0);
}

#[test]
fn a_folder_removed_for_all_devices_stops_everywhere_and_keeps_its_files() {
    let server = HttpMemoryServer::start();
    let first = Pc::new("NucBox", &server.url());
    let second = Pc::new("MINI-S", &server.url());
    let a = first.root("notes");
    fs::write(a.join("a.md"), "one").unwrap();
    let id = first.add(&a, "notes");
    let b = second.root("notes");
    second.add(&b, "notes");

    first.host().remove_all(&id).unwrap();
    eventually("left", || first.host().view().folders.is_empty());
    assert!(server.remote("observer").folders().unwrap().is_empty());

    second.host().sync_now(None);
    eventually("told", || second.host().view().folders.is_empty());
    assert_eq!(second.host().take_removed(), ["notes"]);
    assert!(second.host().take_removed().is_empty());
    for root in [&a, &b] {
        assert_eq!(fs::read_to_string(root.join("a.md")).unwrap(), "one");
        assert!(!root.join(".pino-sync").join("folder.json").exists());
    }
}

#[test]
fn only_a_folder_from_the_picker_is_taken() {
    let picked = Picked::default();
    assert!(picked.check("/home/u/notes").is_err());
    picked.keep("/home/u/notes");
    picked.check("/home/u/notes").unwrap();
    assert!(picked.check("/home/u").is_err());
}

const SETTINGS: &str = "fixplor/settings.jsonc";
const HERE: &str = "{\"version\":1,\"places\":[{\"id\":\"a\"}]}";
const THERE: &str = "{\"version\":1,\"places\":[{\"id\":\"b\"},{\"id\":\"c\"}]}";

/// Each app has run in the version which 「アプリの設定」 needs, and Fixplor has settings and a password.
fn apps_of(pc: &Pc, settings: &str) -> PathBuf {
    let works = pc.works();
    for (app, ids) in [
        ("fixplor", "\"index-ignore\",\"settings\""),
        ("disnans", "\"settings\""),
    ] {
        let local = works.join(app).join("local");
        fs::create_dir_all(&local).unwrap();
        let state = format!("{{\"schemaVersion\":1,\"migratedIds\":[{ids}]}}");
        fs::write(local.join("migration-state.json"), state).unwrap();
    }
    fs::create_dir_all(works.join("fixplor/secrets")).unwrap();
    fs::write(works.join("fixplor/secrets/dav-creds.json"), "a password").unwrap();
    let file = works.join(SETTINGS);
    fs::write(&file, settings).unwrap();
    file
}

fn app_settings_on(server: &Arc<dyn TestServer>) -> Vec<(String, String)> {
    let client = Client::builder().no_proxy().build().unwrap();
    let remote = HttpRemote::app_settings(&server.url(), "observer", client);
    match remote.folders().unwrap().as_slice() {
        [] => Vec::new(),
        [folder] => files_of(&remote, &folder.id),
        more => panic!("one folder: {more:?}"),
    }
}

#[test]
fn a_second_device_takes_the_app_settings_and_can_put_its_own_back() {
    let server = HttpMemoryServer::start();
    let first = Pc::made("NucBox", &server.url(), true);
    let theirs = apps_of(&first, HERE);
    let check = first.host().check_app_settings().unwrap();
    assert!(!check.exists && check.upload == 1 && check.download == 0);
    assert!(first.host().start_app_settings(None).unwrap());
    let folder = first.until("started", |f| f.state == State::UpToDate);
    assert!(folder.app_settings && folder.name == "アプリの設定");
    assert!(server.remote("observer").folders().unwrap().is_empty());
    assert_eq!(
        app_settings_on(&server),
        [(SETTINGS.to_owned(), HERE.to_owned())]
    );
    assert_eq!(
        first.host().start_app_settings(None).unwrap_err(),
        "追加済みです"
    );

    let second = Pc::made("MINI-S", &server.url(), true);
    let own = apps_of(&second, THERE);
    let check = second.host().check_app_settings().unwrap();
    assert!(check.exists && check.different_paths == [SETTINGS]);
    // a screen which showed an empty server is not taken for the choice
    assert!(!second.host().start_app_settings(None).unwrap());
    assert!(second.host().view().folders.is_empty() && holds(&own, THERE));
    let download = Some(JoinChoice::Download);
    assert!(second.host().start_app_settings(download).unwrap());
    let id = second.until("taken", |f| f.state == State::UpToDate).id;
    eventually("the server's", || holds(&own, HERE));
    assert!(holds(&theirs, HERE));

    assert!(second.host().remove(&id).is_err());
    assert!(second.host().remove_all(&id).is_err());
    assert!(second.host().set_excludes(&id, &[], &[]).is_err());

    let page = second.host().versions(&id, SETTINGS, None).unwrap();
    let versions = page.versions;
    let replaced = versions
        .iter()
        .find(|v| v.size == Some(THERE.len() as u64))
        .unwrap_or_else(|| panic!("{versions:?}"));
    let current = versions.iter().find(|v| v.current);
    let current = current.map(|v| v.version.clone());
    second
        .host()
        .restore(&id, SETTINGS, &replaced.version, current)
        .unwrap();
    second.host().sync_now(None);
    eventually("put back", || holds(&own, THERE));

    let third = Pc::made("Desk", &server.url(), true);
    let mine = "{\"version\":1,\"places\":[]}";
    apps_of(&third, mine);
    let upload = Some(JoinChoice::Upload);
    assert!(third.host().start_app_settings(upload).unwrap());
    eventually("its own", || {
        app_settings_on(&server) == [(SETTINGS.to_owned(), mine.to_owned())]
    });
}

#[test]
fn an_app_of_an_older_version_is_named_and_left_alone() {
    let server = HttpMemoryServer::start();
    let pc = Pc::made("NucBox", &server.url(), true);
    let file = pc.works().join(SETTINGS);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, HERE).unwrap();
    assert_eq!(
        pc.host().check_app_settings().unwrap().outdated,
        ["fixplor"]
    );
    assert!(pc.host().start_app_settings(None).unwrap());
    let folder = pc.until("started", |f| f.state == State::UpToDate);
    assert_eq!(folder.outdated, ["fixplor"]);
    assert!(app_settings_on(&server).is_empty());

    apps_of(&pc, HERE);
    pc.host().sync_now(None);
    eventually("sent", || !app_settings_on(&server).is_empty());
    assert!(pc.folder().outdated.is_empty());
}

#[test]
fn a_phone_takes_the_settings_of_its_apps_and_names_one_to_be_updated() {
    let server = HttpMemoryServer::start();
    let pc = Pc::made("NucBox", &server.url(), true);
    apps_of(&pc, HERE);
    let disnans = "disnans/settings.jsonc";
    fs::write(pc.works().join(disnans), THERE).unwrap();
    assert!(pc.host().start_app_settings(None).unwrap());
    pc.until("started", |f| f.state == State::UpToDate);

    let mut phone = Pc::made("Pixel", &server.url(), true);
    let says = phone.as_phone(&["fixplor"], &["widfull"]);
    let widfull = "widfull/settings.jsonc";
    let layout = "{\"version\":1,\"backgroundDim\":10}";
    fs::create_dir_all(phone.works().join("widfull")).unwrap();
    fs::write(phone.works().join(widfull), layout).unwrap();
    let check = phone.host().check_app_settings().unwrap();
    assert_eq!(check.outdated, ["widfull"]);
    assert_eq!((check.download, check.upload), (1, 0));

    let download = Some(JoinChoice::Download);
    assert!(phone.host().start_app_settings(download).unwrap());
    let folder = phone.until("started", |f| f.state == State::UpToDate);
    assert_eq!(folder.outdated, ["widfull"]);
    eventually("taken", || holds(&phone.works().join(SETTINGS), HERE));
    assert!(!phone.works().join(disnans).exists());
    let both = [(disnans, THERE), (SETTINGS, HERE)].map(|(p, c)| (p.to_owned(), c.to_owned()));
    assert_eq!(app_settings_on(&server), both);

    *says.lock().unwrap() = (vec!["fixplor", "widfull"], Vec::new());
    phone.host().sync_now(None);
    eventually("sent", || app_settings_on(&server).len() == 3);
    assert!(phone.folder().outdated.is_empty());
    assert!(holds(&pc.works().join(disnans), THERE));
}

#[test]
fn app_settings_are_kept_apart_and_can_be_started_anew() {
    let server = HttpMemoryServer::start();
    let mut pc = Pc::made("NucBox", &server.url(), true);
    let file = apps_of(&pc, HERE);
    assert!(pc.host().start_app_settings(None).unwrap());
    pc.until("started", |f| f.state == State::UpToDate);

    // a version before this one reads the list of folders, which does not have it
    let data = pc.works().join("pinohub/local/sync");
    let folders = fs::read_to_string(data.join("folders.json")).unwrap();
    assert!(!folders.contains("apps"), "{folders}");
    assert!(data.join("app-settings.json").is_file());
    pc.end();
    pc.start();
    pc.until("back", |f| f.state == State::UpToDate && f.app_settings);
    assert_eq!(pc.host().view().folders.len(), 1);

    let notes = pc.root("apps");
    assert!(!pc.host().check(text(&notes), "apps").unwrap().exists);

    let other = HttpMemoryServer::start();
    *lock(&pc.address.0) = other.url();
    pc.host().sync_now(None);
    pc.until("gone", |f| f.state == State::ServerChanged);
    assert!(pc.host().start_app_settings(None).unwrap());
    pc.until("again", |f| f.state == State::UpToDate);
    assert_eq!(pc.host().view().folders.len(), 1);
    eventually("sent", || !app_settings_on(&other).is_empty());
    assert!(holds(&file, HERE));
}

#[test]
fn a_server_without_app_settings_is_said() {
    let pc = Pc::made("NucBox", &old_server(), true);
    apps_of(&pc, HERE);
    let view = pc.host().server();
    assert_eq!(view.app_settings.map(|a| a.state), Some("unsupported"));
    assert_eq!(
        pc.host().start_app_settings(None).unwrap_err(),
        "サーバーが未対応です"
    );
    assert!(pc.host().view().folders.is_empty());
    assert!(!pc.works().join(".pino-sync").exists());
}
