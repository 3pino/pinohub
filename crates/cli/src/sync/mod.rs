//! `3pino-works sync …`: asks the running Pinohub (crates/sync-ipc) and shows its answers. Everything is done by the
//! app, as for its screen. What the screen asks about, and what starts a synchronisation, is shown first and done
//! after `y`; where nobody can answer, only with `--yes`.

pub mod args;
mod model;
mod text;

#[cfg(test)]
mod tests;

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use pinohub_sync_ipc::protocol::api::{Choice, RevertMode, RevertResponse};
use pinohub_sync_ipc::protocol::exclude::conditions::{self, Condition};
use pinohub_sync_ipc::protocol::{ChangedFile, ConflictPolicy, Content, FileAction};
use pinohub_sync_ipc::{CallError, Differ, Endpoint, ExcludeEdit, Request, Response};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use self::args::{
    Action, AddArgs, AppSettingsArgs, ConfirmAction, DownloadArgs, ExcludeAction, Keep, Policy,
    Side, Start, SyncArgs,
};
use self::model::{
    Affected, AppSettingsCheck, Check, Compare, Conflict, ConflictDetail, ConflictSide, Entry,
    EntryFiles, ExcludeLists, Excluded, Folder, History, Listed, ListedFile, Problem, ServerFolder,
    Versions, View,
};
use self::text::shown;
use crate::output;

/// The names of 「アプリの設定」 as a `<フォルダ>`.
const APP_SETTINGS: [&str; 2] = ["app-settings", "アプリの設定"];
/// The states of a folder which was not synchronised when `now` ends.
const NOT_SYNCED: [&str; 10] = [
    "confirm",
    "offline",
    "no_server",
    "local_missing",
    "remote_missing",
    "server_changed",
    "disk_full",
    "update_required",
    "unsupported",
    "failed",
];
/// The states of 「アプリの設定」 from which it is started again.
const LOST: [&str; 3] = ["local_missing", "remote_missing", "server_changed"];
/// The states of a folder of which something is still to be done.
const WORKING: [&str; 2] = ["syncing", "reverting"];
/// How often `now` looks whether that is done.
const LOOK_AGAIN: Duration = Duration::from_millis(500);

#[derive(Debug)]
enum Error {
    NotRunning,
    /// Said by the app, or found here: what was asked was not done.
    Failed(String),
    /// Something which the command needs is missing.
    Usage(String),
    /// Not done, and why was said already.
    Incomplete,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl Error {
    fn exit_code(&self) -> u8 {
        match self {
            Self::NotRunning => 3,
            Self::Usage(_) => 2,
            Self::Failed(_) | Self::Incomplete | Self::Io(_) => 1,
        }
    }

    fn message(&self) -> Option<String> {
        match self {
            Self::NotRunning => Some("Pinohub が起動していません".to_owned()),
            Self::Failed(message) | Self::Usage(message) => Some(message.clone()),
            Self::Incomplete => None,
            Self::Io(e) => Some(format!("読み書きできません: {e}")),
        }
    }
}

fn failed<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Failed(message.into()))
}

fn parsed<T: DeserializeOwned>(value: &Value) -> Result<T, Error> {
    T::deserialize(value).map_err(|_| Error::Failed("Pinohub の応答を取得できません".to_owned()))
}

pub async fn run(
    args: &SyncArgs,
    input: &mut dyn BufRead,
    interactive: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    match pinohub_sync_ipc::endpoint() {
        Ok(endpoint) => run_at(&endpoint, args, input, interactive, out, err).await,
        Err(e) => {
            let _ = writeln!(err, "エラー: {}", shown(&e.to_string()));
            1
        }
    }
}

async fn run_at(
    endpoint: &Endpoint,
    args: &SyncArgs,
    input: &mut dyn BufRead,
    interactive: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut session = Session {
        endpoint,
        json: args.json,
        interactive: interactive && !args.json,
        input,
        out,
        err,
    };
    match session.execute(args.action.as_ref()).await {
        Ok(()) => 0,
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            if let Some(message) = e.message() {
                let message = output::escape_human_multiline(&message);
                let _ = writeln!(session.err, "エラー: {message}");
            }
            e.exit_code()
        }
    }
}

struct Session<'a> {
    endpoint: &'a Endpoint,
    json: bool,
    /// A person can be asked.
    interactive: bool,
    input: &'a mut dyn BufRead,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

/// A path of the share as it is written here, with or without `public/`.
fn share_path(name: &str) -> &str {
    let name = name.trim_end_matches('/');
    name.strip_prefix("public/").unwrap_or(name)
}

/// The folder which `name` names among `folders`: by its path of the share, or by its name while one only has it.
fn pick<'a, T>(
    folders: impl Iterator<Item = &'a T>,
    name: &str,
    of: impl Fn(&T) -> (&str, &str),
) -> Result<Option<&'a T>, Error> {
    let folders: Vec<&T> = folders.collect();
    if let Some(found) = folders.iter().find(|f| of(f).1 == share_path(name)) {
        return Ok(Some(found));
    }
    let named: Vec<&&T> = folders.iter().filter(|f| of(f).0 == name).collect();
    match named.as_slice() {
        [] => Ok(None),
        [found] => Ok(Some(found)),
        many => {
            let paths: Vec<String> = many.iter().map(|f| format!("public/{}", of(f).1)).collect();
            failed(format!(
                "同じ名前のフォルダがあります。共有の場所を指定してください: {}",
                paths.join("、")
            ))
        }
    }
}

fn local<'a>(view: &'a View, name: &str) -> Result<Option<&'a Folder>, Error> {
    if APP_SETTINGS.contains(&name) {
        return Ok(view.folders.iter().find(|f| f.app_settings));
    }
    let shared = view.folders.iter().filter(|f| !f.app_settings);
    pick(shared, name, |f| (&f.name, &f.path))
}

/// The folders of the server which this device does not have.
fn others(listed: &Listed) -> impl Iterator<Item = &ServerFolder> {
    let folders = listed.server.iter().flat_map(|server| &server.folders);
    folders.filter(|remote| {
        let mut here = listed.view.folders.iter().filter(|f| !f.app_settings);
        !here.any(|f| f.id == remote.id || f.path == remote.path)
    })
}

/// A folder of this device as the user wrote it: absolute, and without `..`, which would be kept in its path.
fn folder_path(path: &Path) -> Result<PathBuf, Error> {
    let mut path = std::path::absolute(path)?;
    if path.components().any(|c| c == Component::ParentDir) {
        path = fs::canonicalize(&path).map_err(|_| Error::Failed("フォルダがありません".into()))?;
    }
    Ok(path.components().collect())
}

fn text_of(path: &Path) -> Result<String, Error> {
    match path.to_str() {
        Some(path) => Ok(path.to_owned()),
        None => failed("フォルダ名に使えない文字があります"),
    }
}

fn side(content: &Option<Content>) -> Option<pinohub_sync_ipc::Content> {
    content.as_ref().map(|c| pinohub_sync_ipc::Content {
        hash: c.hash.clone(),
        size: c.size,
    })
}

impl Session<'_> {
    async fn execute(&mut self, action: Option<&Action>) -> Result<(), Error> {
        let Some(action) = action else {
            return self.list().await;
        };
        match action {
            Action::Show(f) => self.show(&f.folder).await,
            Action::Add(args) => self.add(args).await,
            Action::Download(args) => self.download(args).await,
            Action::AppSettings(args) => self.app_settings(args).await,
            Action::Now { folder } => self.now(folder.as_deref()).await,
            Action::Pause(f) => self.set_paused(&f.folder, true).await,
            Action::Resume(f) => self.set_paused(&f.folder, false).await,
            Action::Remove {
                folder,
                all,
                confirm,
            } => self.remove(&folder.folder, *all, confirm.yes).await,
            Action::Policy { folder, policy } => self.policy(&folder.folder, *policy).await,
            Action::Confirm {
                folder,
                action,
                confirm,
            } => self.confirm(&folder.folder, *action, confirm.yes).await,
            Action::Conflicts { folder, file } => {
                self.conflicts(&folder.folder, file.as_deref()).await
            }
            Action::Resolve {
                folder,
                file,
                choice,
            } => self.resolve(&folder.folder, file, *choice).await,
            Action::Problems(f) => self.problems(&f.folder).await,
            Action::History {
                folder,
                entry,
                file,
                before,
            } => {
                let folder = self.folder(&folder.folder).await?;
                match (entry, file) {
                    (None, _) => self.history(&folder, before.clone()).await,
                    (Some(entry), None) => self.entry(&folder, entry).await,
                    (Some(entry), Some(file)) => self.difference(&folder, entry, file).await,
                }
            }
            Action::Undo {
                folder,
                entry,
                file,
                confirm,
            } => {
                self.undo(&folder.folder, entry, file.as_deref(), confirm.yes)
                    .await
            }
            Action::Rollback {
                folder,
                entry,
                confirm,
            } => self.rollback(&folder.folder, entry, confirm.yes).await,
            Action::Versions {
                folder,
                file,
                before,
            } => {
                self.versions(&folder.folder, file.as_deref(), before.clone())
                    .await
            }
            Action::Restore {
                folder,
                file,
                version,
            } => self.restore(&folder.folder, file, version).await,
            Action::Exclude { folder, action } => {
                self.exclude(&folder.folder, action.as_ref()).await
            }
        }
    }

    fn say(&mut self, line: impl AsRef<str>) -> Result<(), Error> {
        // What is shown for a person is not part of the JSON
        if !self.json {
            writeln!(self.out, "{}", line.as_ref())?;
        }
        Ok(())
    }

    fn say_all(&mut self, lines: impl IntoIterator<Item = String>) -> Result<(), Error> {
        lines.into_iter().try_for_each(|line| self.say(line))
    }

    /// The one JSON value of a command.
    fn print(&mut self, value: &Value) -> Result<(), Error> {
        if self.json {
            let line = output::json_value(value).map_err(io::Error::from)?;
            writeln!(self.out, "{line}")?;
        }
        Ok(())
    }

    fn done(&mut self, message: &str) -> Result<(), Error> {
        self.say(message)?;
        self.print(&json!({ "done": true }))
    }

    async fn call(&mut self, request: Request) -> Result<Value, Error> {
        match pinohub_sync_ipc::call(self.endpoint, &request).await {
            Ok(Response::Ok(value)) => Ok(value),
            Ok(Response::Error(message)) => failed(message),
            Err(CallError::NotRunning) => Err(Error::NotRunning),
            Err(CallError::NoAnswer(_)) => failed("Pinohub から応答がありません"),
        }
    }

    async fn get<T: DeserializeOwned>(&mut self, request: Request) -> Result<T, Error> {
        parsed(&self.call(request).await?)
    }

    /// The folders; with `server`, also what the server says of all of them.
    async fn listed(&mut self, server: bool) -> Result<(Value, Listed), Error> {
        let value = self.call(Request::List { server }).await?;
        let listed: Listed = parsed(&value)?;
        if listed.view.unreadable {
            return failed("同期の設定を読み込めません");
        }
        Ok((value, listed))
    }

    /// A folder of this device.
    async fn folder(&mut self, name: &str) -> Result<Folder, Error> {
        let (_, listed) = self.listed(false).await?;
        if let Some(found) = local(&listed.view, name)? {
            return Ok(found.clone());
        }
        let app_settings = APP_SETTINGS.contains(&name);
        let elsewhere = app_settings || {
            let (_, listed) = self.listed(true).await?;
            pick(others(&listed), name, |f| (&f.name, &f.path))?.is_some()
        };
        if elsewhere {
            failed(format!("このデバイスに未追加です: {}", shown(name)))
        } else {
            failed(format!("フォルダがありません: {}", shown(name)))
        }
    }

    /// Whether what was shown is to be done. `question` is asked before `[y/N]`; empty when the lines shown ask.
    fn agreed(&mut self, question: &str, yes: bool) -> Result<bool, Error> {
        if yes {
            return Ok(true);
        }
        if !self.interactive {
            writeln!(self.err, "--yes を付けると実行します")?;
            return Ok(false);
        }
        let space = if question.is_empty() { "" } else { " " };
        write!(self.err, "{question}{space}[y/N] ")?;
        self.err.flush()?;
        let mut answer = String::new();
        self.input.read_line(&mut answer)?;
        if matches!(answer.trim(), "y" | "Y" | "yes") {
            return Ok(true);
        }
        writeln!(self.err, "中止しました")?;
        Ok(false)
    }

    /// [`Self::agreed`], and otherwise ends with what was shown as the JSON.
    fn ask(&mut self, question: &str, yes: bool, mut preview: Value) -> Result<(), Error> {
        if self.agreed(question, yes)? {
            return Ok(());
        }
        preview["done"] = false.into();
        self.print(&preview)?;
        Err(Error::Incomplete)
    }

    async fn list(&mut self) -> Result<(), Error> {
        let (value, listed) = self.listed(true).await?;
        let mut all = value["view"].clone();
        all["server"] = value["server"].clone();
        self.print(&all)?;
        let server = listed.server.as_ref();
        if let Some(state) = server.and_then(|s| text::server_state(&s.state)) {
            self.say(format!("サーバー: {state}"))?;
        }
        // 「アプリの設定」 first, as on the screen
        match listed.view.folders.iter().find(|f| f.app_settings) {
            Some(folder) => self.say_all(text::folder(folder))?,
            None if server.is_some_and(|s| s.app_settings.is_some()) => {
                self.say("アプリの設定: このデバイスに未追加")?;
            }
            None => {}
        }
        let mut any = false;
        for folder in listed.view.folders.iter().filter(|f| !f.app_settings) {
            self.say_all(text::folder(folder))?;
            any = true;
        }
        for folder in others(&listed) {
            self.say_all(text::remote_folder(folder))?;
            any = true;
        }
        if !any {
            self.say("同期フォルダはありません")?;
        }
        Ok(())
    }

    async fn show(&mut self, name: &str) -> Result<(), Error> {
        let (value, listed) = self.listed(true).await?;
        let server = listed.server.as_ref();
        let me = server.map_or("", |s| s.me.as_str());
        let app_settings = APP_SETTINGS.contains(&name);
        let of_server = |id: Option<&str>| {
            if app_settings {
                server?.app_settings.as_ref()?.folder.as_ref()
            } else {
                server?.folders.iter().find(|f| Some(f.id.as_str()) == id)
            }
        };
        let Some(folder) = local(&listed.view, name)? else {
            if app_settings {
                // It is always in the list: also before any device has started it
                let raw = &value["server"]["appSettings"]["folder"];
                self.print(&json!({ "folder": null, "server": raw }))?;
                self.say("アプリの設定: このデバイスに未追加")?;
                return match of_server(None) {
                    Some(remote) => self.say_devices(&remote.devices, me),
                    None => Ok(()),
                };
            }
            let Some(remote) = pick(others(&listed), name, |f| (&f.name, &f.path))? else {
                return failed(format!("フォルダがありません: {}", shown(name)));
            };
            let mut folders = value["server"]["folders"].as_array().into_iter().flatten();
            let raw = folders.find(|f| f["id"] == remote.id.as_str());
            self.print(&json!({ "folder": null, "server": raw }))?;
            self.say_all(text::remote_folder(remote))?;
            self.say(format!(
                "  ファイル: {}",
                text::files(remote.files, remote.bytes)
            ))?;
            return self.say_devices(&remote.devices, me);
        };
        let excluded = if folder.app_settings {
            None
        } else {
            // Not counted while the server is away, as on the screen
            let request = Request::Excluded {
                id: folder.id.clone(),
            };
            self.get::<Excluded>(request).await.ok()
        };
        let remote = of_server(Some(&folder.id));
        let raw = value["view"]["folders"].as_array().into_iter().flatten();
        self.print(&json!({
            "folder": raw.clone().find(|f| f["id"] == folder.id.as_str()),
            "devices": remote.map(|r| &r.devices),
            "excluded": excluded.as_ref().map(|e| e.files),
        }))?;
        self.say_all(text::folder(folder))?;
        if let Some(waiting) = &folder.confirm {
            let what = text::confirm(waiting, folder.app_settings);
            self.say(format!("  確認が必要: {what}"))?;
            if waiting.rolled_back {
                self.say("  サーバーが以前の状態に戻っています")?;
            }
        }
        if folder.watch_failed {
            self.say("  変更の送信に最大 10 分")?;
        }
        self.say(format!(
            "  競合したとき: {}",
            text::policy(folder.policy.as_deref())
        ))?;
        if let Some(excluded) = excluded {
            self.say(format!("  対象外: {} 件", excluded.files))?;
        }
        match remote {
            Some(remote) => self.say_devices(&remote.devices, me),
            None => Ok(()),
        }
    }

    fn say_devices(
        &mut self,
        devices: &[pinohub_sync_ipc::protocol::Device],
        me: &str,
    ) -> Result<(), Error> {
        if devices.is_empty() {
            return Ok(());
        }
        self.say("  デバイス")?;
        // This device's first
        let mine = devices.iter().filter(|d| d.id == me);
        for device in mine.chain(devices.iter().filter(|d| d.id != me)) {
            self.say(format!("    {}", text::device(device, me)))?;
        }
        Ok(())
    }

    async fn add(&mut self, args: &AddArgs) -> Result<(), Error> {
        let root = folder_path(&args.path)?;
        if !root.is_dir() {
            return failed(format!(
                "フォルダがありません: {}",
                shown(&root.to_string_lossy())
            ));
        }
        // A new folder is named on the share as it is here
        let path = match &args.share {
            Some(share) => share_path(share).to_owned(),
            None => match root.file_name() {
                Some(name) => text_of(Path::new(name))?,
                None => return Err(Error::Usage("--share を指定してください".into())),
            },
        };
        let root = text_of(&root)?;
        self.start(
            root,
            path,
            &args.start,
            "開始しますか？",
            "同期を開始しました",
        )
        .await
    }

    async fn download(&mut self, args: &DownloadArgs) -> Result<(), Error> {
        let name = args.folder.folder.as_str();
        if APP_SETTINGS.contains(&name) {
            return Err(Error::Usage(
                "アプリの設定は app-settings で開始します".into(),
            ));
        }
        let (_, listed) = self.listed(true).await?;
        if let Some(state) = listed
            .server
            .as_ref()
            .and_then(|s| text::server_state(&s.state))
        {
            return failed(state);
        }
        let Some(remote) = pick(others(&listed), name, |f| (&f.name, &f.path))? else {
            return if local(&listed.view, name)?.is_some() {
                failed("追加済みです")
            } else {
                failed(format!("フォルダがありません: {}", shown(name)))
            };
        };
        let root = match &args.path {
            Some(path) => text_of(&folder_path(path)?)?,
            None => {
                let name = remote.name.clone();
                self.get(Request::DefaultFolder { name }).await?
            }
        };
        let path = remote.path.clone();
        self.start(
            root,
            path,
            &args.start,
            "ダウンロードしますか？",
            "ダウンロードを開始しました",
        )
        .await
    }

    /// Shows what adding the folder would do, and does it.
    async fn start(
        &mut self,
        root: String,
        path: String,
        start: &Start,
        question: &str,
        started: &str,
    ) -> Result<(), Error> {
        let value = self
            .call(Request::Check {
                root: root.clone(),
                path: path.clone(),
                exclude: start.exclude.clone(),
            })
            .await?;
        let check: Check = parsed(&value)?;
        let preview = json!({ "root": root, "path": path, "check": value });
        self.say(format!("{} → public/{}", shown(&root), shown(&path)))?;
        if check.exists {
            self.say(format!(
                "ダウンロード: {}",
                text::files(check.remote_only, check.remote_only_bytes)
            ))?;
            if check.local_only > 0 {
                self.say(format!(
                    "アップロード: {}",
                    text::files(check.local_only, check.local_only_bytes)
                ))?;
            }
        } else {
            self.say(format!(
                "アップロード: {}",
                text::files(check.local_files, check.local_bytes)
            ))?;
            if check.remote_known && check.remote_files > 0 {
                self.say(format!(
                    "共有のファイル: {}",
                    text::files(check.remote_files, check.remote_bytes)
                ))?;
            }
        }
        if check.unsyncable > 0 {
            self.say(format!("同期できないファイル: {} 件", check.unsyncable))?;
        }
        self.say(format!("対象外: {} 件", check.excluded))?;
        if check.different > 0 {
            self.say(format!("内容が違うファイル: {} 件", check.different))?;
            self.say_all(
                check
                    .different_paths
                    .iter()
                    .map(|p| format!("  {}", shown(p))),
            )?;
        }
        if !check.tools.is_empty() {
            self.say(format!(
                "{} が同期しているフォルダです",
                shown(&check.tools.join("、"))
            ))?;
        }
        if check.different > 0 && start.differ.is_none() {
            self.print(&preview)?;
            return Err(Error::Usage(
                "内容が違うファイルがあります。--differ download か --differ upload を指定してください".into(),
            ));
        }
        self.ask(question, start.confirm.yes, preview)?;
        let added: bool = self
            .get(Request::Add {
                if_empty: !check.exists && check.local_files > 0,
                choice: start.differ.map(differ).filter(|_| check.different > 0),
                root,
                path,
                all: check.all,
                here: check.here,
            })
            .await?;
        if !added {
            return failed("共有のファイルを確認してください");
        }
        self.done(started)
    }

    async fn app_settings(&mut self, args: &AppSettingsArgs) -> Result<(), Error> {
        let (_, listed) = self.listed(false).await?;
        let here = listed.view.folders.iter().find(|f| f.app_settings);
        if here.is_some_and(|f| !LOST.contains(&f.state.as_str())) {
            return failed("追加済みです");
        }
        let value = self.call(Request::AppSettingsCheck).await?;
        let check: AppSettingsCheck = parsed(&value)?;
        let preview = json!({ "check": value });
        self.say("アプリの設定")?;
        let differs = check.exists && !check.different_paths.is_empty();
        if !check.exists {
            self.say("このデバイスの設定を、他のデバイスで使います")?;
        } else if !differs {
            self.say("他のデバイスの設定を使います")?;
        } else {
            self.say(format!(
                "内容が違う {} 件は、以前の版に残ります",
                check.different_paths.len()
            ))?;
            self.say_all(
                check
                    .different_paths
                    .iter()
                    .map(|p| format!("  {}", shown(p))),
            )?;
        }
        if check.download > 0 {
            self.say(format!("ダウンロード: {} 件", check.download))?;
        }
        if check.upload > 0 {
            self.say(format!("アップロード: {} 件", check.upload))?;
        }
        self.say_all(text::outdated(&check.outdated))?;
        if !check.tools.is_empty() {
            self.say(format!(
                "{} が同期しているフォルダです",
                shown(&check.tools.join("、"))
            ))?;
        }
        if differs && args.differ.is_none() {
            self.print(&preview)?;
            return Err(Error::Usage(
                "内容が違うファイルがあります。--differ download か --differ upload を指定してください".into(),
            ));
        }
        self.ask("開始しますか？", args.confirm.yes, preview)?;
        let choice = check
            .exists
            .then(|| args.differ.map_or(Differ::Download, differ));
        let started: bool = self.get(Request::AppSettingsStart { choice }).await?;
        if !started {
            return failed("他のデバイスが開始しました。もう一度実行してください");
        }
        self.done("同期を開始しました")
    }

    async fn now(&mut self, name: Option<&str>) -> Result<(), Error> {
        let id = match name {
            Some(name) => Some(self.folder(name).await?.id),
            None => None,
        };
        let asked = |folder: &&Folder| id.as_ref().is_none_or(|id| *id == folder.id);
        let mut value = self.call(Request::Now { id: id.clone() }).await?;
        // The app answers after one cycle. A file which was just written waits for the next: looked at until
        // nothing is left over.
        let view = loop {
            let view: View = parsed(&value)?;
            let working = view
                .folders
                .iter()
                .filter(asked)
                .any(|f| !f.paused && WORKING.contains(&f.state.as_str()));
            if !working {
                break view;
            }
            tokio::time::sleep(LOOK_AGAIN).await;
            value = self.call(Request::List { server: false }).await?["view"].take();
        };
        self.print(&value)?;
        let mut synced = true;
        let mut any = false;
        for folder in view.folders.iter().filter(asked) {
            self.say_all(text::folder(folder))?;
            synced &= folder.paused || !NOT_SYNCED.contains(&folder.state.as_str());
            any = true;
        }
        if !any {
            self.say("同期フォルダはありません")?;
        }
        if synced {
            Ok(())
        } else {
            Err(Error::Incomplete)
        }
    }

    async fn set_paused(&mut self, name: &str, paused: bool) -> Result<(), Error> {
        let folder = self.folder(name).await?;
        let id = folder.id;
        self.call(Request::SetPaused { id, paused }).await?;
        self.done(if paused {
            "一時停止しました"
        } else {
            "再開しました"
        })
    }

    async fn remove(&mut self, name: &str, all: bool, yes: bool) -> Result<(), Error> {
        let folder = self.folder(name).await?;
        if folder.app_settings {
            return failed("アプリの設定は解除できません");
        }
        let (question, body) = if all {
            (
                "全デバイスで解除しますか？",
                "すべてのデバイスと共有のファイルは残ります。",
            )
        } else {
            ("このデバイスで解除しますか？", "ファイルは残ります。")
        };
        self.say(format!("{}: {question}", shown(&folder.name)))?;
        self.say(body)?;
        let preview = json!({ "name": folder.name, "path": folder.path, "all": all });
        self.ask("", yes, preview)?;
        let id = folder.id;
        self.call(Request::Remove { id, all }).await?;
        self.done("解除しました")
    }

    async fn policy(&mut self, name: &str, policy: Option<Policy>) -> Result<(), Error> {
        let id = self.folder(name).await?.id;
        match policy {
            Some(policy) => {
                let (policy, named) = match policy {
                    Policy::Manual => (ConflictPolicy::Manual, "manual"),
                    Policy::Latest => (ConflictPolicy::Latest, "latest"),
                };
                self.call(Request::SetPolicy { id, policy }).await?;
                self.done(&format!("競合したとき: {}", text::policy(Some(named))))
            }
            None => {
                // The server is asked: the setting is the folder's on the server
                let (_, listed) = self.listed(true).await?;
                let folder = listed.view.folders.iter().find(|f| f.id == id);
                let policy = folder.and_then(|f| f.policy.as_deref());
                self.print(&json!({ "policy": policy }))?;
                self.say(format!("競合したとき: {}", text::policy(policy)))
            }
        }
    }

    async fn confirm(
        &mut self,
        name: &str,
        action: Option<ConfirmAction>,
        yes: bool,
    ) -> Result<(), Error> {
        let folder = self.folder(name).await?;
        let Some(waiting) = folder.confirm else {
            let none = "確認が必要な変更はありません";
            return if action.is_some() {
                failed(none)
            } else {
                self.print(&json!({ "confirm": null }))?;
                self.say(none)
            };
        };
        // Of a change of the share itself the server tells the numbers only
        let files: Vec<Affected> = if waiting.source == "share" {
            Vec::new()
        } else {
            let request = Request::Affected {
                id: folder.id.clone(),
                token: waiting.token.clone(),
            };
            self.get(request).await?
        };
        let what = text::confirm(&waiting, folder.app_settings);
        self.say(format!("{}: {what}", shown(&folder.name)))?;
        if waiting.rolled_back {
            self.say("サーバーが以前の状態に戻っています")?;
        }
        self.say_all(files.iter().map(|file| {
            let action = if file.deleted { "削除" } else { "変更" };
            format!("  {action}  {}", shown(&file.path))
        }))?;
        let listed: Vec<Value> = files
            .iter()
            .map(|f| json!({ "path": f.path, "deleted": f.deleted }))
            .collect();
        let preview = json!({
            "confirm": {
                "source": waiting.source,
                "deleted": waiting.deleted,
                "changed": waiting.changed,
                "added": waiting.added,
                "rolledBack": waiting.rolled_back,
            },
            "files": listed,
        });
        let id = folder.id;
        let token = waiting.token;
        match action {
            None => self.print(&preview),
            Some(ConfirmAction::Apply) => {
                self.ask("反映しますか？", yes, preview)?;
                self.call(Request::Approve { id, token }).await?;
                self.done("反映を開始しました")
            }
            Some(ConfirmAction::Undo) => {
                // As on the screen: bringing back deleted files only takes nothing away, and is not asked
                if waiting.changed > 0 || waiting.added > 0 {
                    let side = if folder.app_settings {
                        "サーバー"
                    } else {
                        "共有"
                    };
                    if waiting.changed > 0 {
                        self.say(match waiting.source.as_str() {
                            "this" => "このデバイスのファイルは前の内容になります。".into(),
                            "server" => {
                                "このデバイスの内容が、他のデバイスにも反映されます。".into()
                            }
                            _ => format!("{side}のファイルは前の内容になります。"),
                        })?;
                    }
                    if waiting.added > 0 {
                        self.say(format!(
                            "追加の {} 件は、{side}から削除します。履歴から戻せます。",
                            waiting.added
                        ))?;
                    }
                    let question = if waiting.changed > 0 {
                        format!("変更 {} 件を元に戻しますか？", waiting.changed)
                    } else {
                        "元に戻しますか？".into()
                    };
                    self.ask(&question, yes, preview)?;
                }
                let complete: bool = self.get(Request::Revert { id, token }).await?;
                self.done(if complete {
                    "元に戻しました"
                } else {
                    "元に戻す処理中"
                })
            }
        }
    }

    /// The conflicts of a folder which `file` names: by the file, or by the conflict's id.
    async fn conflicts_of(&mut self, id: &str, file: &str) -> Result<Vec<Conflict>, Error> {
        let request = Request::Conflicts { id: id.to_owned() };
        let mut found: Vec<Conflict> = self.get(request).await?;
        found.retain(|c| c.id == file || c.path == file);
        if found.is_empty() {
            return failed(format!("競合がありません: {}", shown(file)));
        }
        Ok(found)
    }

    async fn conflicts(&mut self, name: &str, file: Option<&str>) -> Result<(), Error> {
        let id = self.folder(name).await?.id;
        let Some(file) = file else {
            let value = self.call(Request::Conflicts { id }).await?;
            let conflicts: Vec<Conflict> = parsed(&value)?;
            self.print(&value)?;
            if conflicts.is_empty() {
                return self.say("競合はありません");
            }
            return self.say_all(conflicts.iter().map(|c| {
                format!(
                    "{}  {}  {}  {}",
                    shown(&c.id),
                    text::time(c.at_ms),
                    text::who(&c.who, "共有から"),
                    shown(&c.path)
                )
            }));
        };
        let mut details = Vec::new();
        for conflict in self.conflicts_of(&id, file).await? {
            let request = Request::Conflict {
                id: id.clone(),
                conflict: conflict.id,
            };
            details.push(self.call(request).await?);
        }
        self.print(&Value::Array(details.clone()))?;
        for value in &details {
            let detail: ConflictDetail = parsed(value)?;
            self.say(format!("{}  {}", shown(&detail.path), shown(&detail.id)))?;
            let line = |side: &ConflictSide| {
                let mine = if side.who.this_device {
                    "このデバイス、"
                } else {
                    ""
                };
                format!(
                    "{}、{mine}{}、{}",
                    text::who(&side.who, "共有から"),
                    text::time(side.time_ms),
                    text::size(side.size)
                )
            };
            let current = detail.current.as_ref();
            self.say(format!(
                "  current: {}",
                current.map_or_else(|| "削除されています".to_owned(), line)
            ))?;
            self.say(format!("  other: {}", line(&detail.kept)))?;
            let texts = (
                current.and_then(|side| side.text.as_deref()),
                detail.kept.text.as_deref(),
            );
            if let (Some(current), Some(other)) = texts {
                self.say("--- current")?;
                self.say("+++ other")?;
                self.say_all(text::diff(current, other))?;
            }
        }
        Ok(())
    }

    async fn resolve(&mut self, name: &str, file: &str, keep: Keep) -> Result<(), Error> {
        let folder = self.folder(name).await?;
        let found = self.conflicts_of(&folder.id, file).await?;
        let [conflict] = found.as_slice() else {
            let ids: Vec<String> = found.iter().map(|c| shown(&c.id)).collect();
            return failed(format!(
                "同じファイルの競合が複数あります。ID を指定してください: {}",
                ids.join("、")
            ));
        };
        let request = Request::Conflict {
            id: folder.id.clone(),
            conflict: conflict.id.clone(),
        };
        let detail: ConflictDetail = self.get(request).await?;
        let current = detail.current.as_ref();
        // The names of the screen's buttons
        let device = |side: &ConflictSide| text::who(&side.who, "共有から");
        let same = current.is_some_and(|current| device(current) == device(&detail.kept));
        let named = |side: &ConflictSide, otherwise: &str| {
            if same {
                otherwise.to_owned()
            } else if side.who.device.is_empty() {
                "共有の版".to_owned()
            } else {
                format!("{} の版", shown(&side.who.device))
            }
        };
        let (choice, message) = match keep {
            Keep::Current => (
                Choice::Current,
                current.map_or_else(
                    || "削除を維持しました".to_owned(),
                    |side| format!("{}にしました", named(side, "現在の版")),
                ),
            ),
            Keep::Other => (
                Choice::Conflict,
                format!("{}にしました", named(&detail.kept, "もう一方の版")),
            ),
            Keep::Both => {
                // A copy of an app's settings would be read by nothing
                if current.is_none() || folder.app_settings {
                    return failed("両方は残せません");
                }
                (Choice::Both, "両方を残しました".to_owned())
            }
        };
        self.call(Request::Resolve {
            id: folder.id,
            conflict: detail.id,
            choice,
            current_version: detail.current_version,
        })
        .await?;
        self.done(&message)
    }

    async fn problems(&mut self, name: &str) -> Result<(), Error> {
        let id = self.folder(name).await?.id;
        let value = self.call(Request::Problems { id }).await?;
        let problems: Vec<Problem> = parsed(&value)?;
        self.print(&value)?;
        if problems.is_empty() {
            return self.say("ありません");
        }
        self.say_all(
            problems
                .iter()
                .map(|p| format!("{}: {}", shown(&p.path), text::problem(&p.kind))),
        )
    }

    async fn history(&mut self, folder: &Folder, before: Option<String>) -> Result<(), Error> {
        let id = folder.id.clone();
        let value = self.call(Request::History { id, before }).await?;
        let history: History = parsed(&value)?;
        self.print(&value)?;
        if history.changes.is_empty() {
            return self.say("変更はありません");
        }
        self.say_all(history.changes.iter().map(|entry| {
            format!(
                "{}  {}  {}  {}  {}",
                shown(&entry.id),
                text::time(entry.at_ms),
                text::who(&entry.who, "共有"),
                text::entry_counts(&entry.counts),
                text::entry_title(entry)
            )
        }))?;
        match &history.next {
            Some(next) => self.say(format!("続き: --before {}", shown(next))),
            None => Ok(()),
        }
    }

    /// An entry of the history with all its files.
    async fn entry_files(
        &mut self,
        id: &str,
        change: &str,
    ) -> Result<(Value, Entry, Vec<ChangedFile>), Error> {
        let mut after = None;
        let mut all: Option<Value> = None;
        loop {
            let request = Request::Change {
                id: id.to_owned(),
                change: change.to_owned(),
                after,
            };
            let mut value = self.call(request).await?;
            let next = value["next"].as_str().map(str::to_owned);
            match &mut all {
                None => all = Some(value),
                Some(all) => {
                    if let (Some(files), Some(more)) =
                        (all["files"].as_array_mut(), value["files"].as_array_mut())
                    {
                        files.append(more);
                    }
                    all["next"] = value["next"].take();
                }
            }
            match next {
                Some(next) => after = Some(next),
                None => break,
            }
        }
        let value = all.unwrap_or_default();
        let entry: EntryFiles = parsed(&value)?;
        Ok((value, entry.change, entry.files))
    }

    async fn entry(&mut self, folder: &Folder, change: &str) -> Result<(), Error> {
        let (value, entry, files) = self.entry_files(&folder.id, change).await?;
        self.print(&value)?;
        self.say(format!(
            "{}  {}",
            text::time(entry.at_ms),
            text::who(&entry.who, "共有")
        ))?;
        self.say(text::entry_counts(&entry.counts))?;
        self.say_all(files.iter().map(|file| {
            let dir = if file.dir { "/" } else { "" };
            let from = file
                .from
                .as_ref()
                .map_or_else(String::new, |from| format!(" ← {}", shown(from)));
            format!(
                "  {}  {}{dir}{from}",
                text::action(file.action),
                shown(&file.path)
            )
        }))
    }

    async fn difference(&mut self, folder: &Folder, change: &str, path: &str) -> Result<(), Error> {
        let (_, _, files) = self.entry_files(&folder.id, change).await?;
        let file = file_of(files, path)?;
        let heading = format!("{}  {}", text::action(file.action), shown(&file.path));
        // A move without a new content has nothing to compare
        if file.before.as_ref().map(|c| &c.hash) == file.after.as_ref().map(|c| &c.hash) {
            self.print(&json!({ "file": file, "compare": null }))?;
            self.say(heading)?;
            return self.say("内容は同じです");
        }
        let request = Request::Compare {
            id: folder.id.clone(),
            path: file.path.clone(),
            before: side(&file.before),
            after: side(&file.after),
        };
        let mut value = self.call(request).await?;
        let compare: Compare = parsed(&value)?;
        if matches!(compare, Compare::Image {}) {
            // Not the images themselves
            value = json!({ "kind": "image" });
        }
        self.print(&json!({ "file": file, "compare": value }))?;
        self.say(heading)?;
        match compare {
            Compare::Text { before, after } => self.say_all(text::diff(
                before.as_deref().unwrap_or_default(),
                after.as_deref().unwrap_or_default(),
            )),
            Compare::Image {} | Compare::Other => {
                for (name, content) in [("前", &file.before), ("後", &file.after)] {
                    if let Some(content) = content {
                        self.say(format!("{name}: {}", text::size(content.size)))?;
                    }
                }
                Ok(())
            }
        }
    }

    /// Counts what taking back would do, asks with `question`, and does it.
    #[allow(clippy::too_many_arguments)]
    async fn take_back(
        &mut self,
        id: String,
        change: &str,
        mode: RevertMode,
        path: Option<String>,
        yes: bool,
        question: Question,
    ) -> Result<(), Error> {
        let request = |preview| Request::TakeBack {
            id: id.clone(),
            change: change.to_owned(),
            mode,
            path: path.clone(),
            preview,
        };
        let value = self.call(request(true)).await?;
        let counted: RevertResponse = parsed(&value)?;
        if counted.reverted == 0 {
            return failed(question.nothing);
        }
        self.say((question.title)(counted.reverted))?;
        if counted.removed > 0 && !question.deletes {
            self.say(format!("{} 件を削除します。", counted.removed))?;
        }
        if counted.later > 0 {
            self.say("後の変更があります。")?;
        }
        if counted.skipped > 0 {
            self.say(format!("後で変更された {} 件は除きます。", counted.skipped))?;
        }
        self.ask("", yes, json!({ "counted": value }))?;
        let result: RevertResponse = self.get(request(false)).await?;
        if result.failed > 0 {
            return failed(format!("{} 件を戻せませんでした", result.failed));
        }
        self.done(question.done)
    }

    async fn undo(
        &mut self,
        name: &str,
        change: &str,
        path: Option<&str>,
        yes: bool,
    ) -> Result<(), Error> {
        let id = self.folder(name).await?.id;
        let (_, entry, files) = self.entry_files(&id, change).await?;
        let Some(path) = path else {
            let at = text::time(entry.at_ms);
            let question = Question {
                title: Box::new(move |n| format!("{at} の変更 {n} 件を取り消しますか？")),
                done: "取り消しました",
                nothing: "戻せるファイルがありません",
                deletes: false,
            };
            return self
                .take_back(id, change, RevertMode::Undo, None, yes, question)
                .await;
        };
        let file = file_of(files, path)?;
        // One which came and went within the entry has nothing to go back to: it is in its versions
        if file.before.is_none() && file.after.is_none() {
            return failed("戻せるファイルがありません");
        }
        let added = file.action == FileAction::Added;
        let name = shown(file.path.rsplit('/').next().unwrap_or(&file.path));
        let question = if added {
            Question {
                title: Box::new(move |_| format!("{name} を削除しますか？")),
                done: "削除しました",
                nothing: "削除するファイルがありません",
                deletes: true,
            }
        } else {
            Question {
                title: Box::new(move |_| format!("{name} を復元しますか？")),
                done: "復元しました",
                nothing: "戻せるファイルがありません",
                deletes: false,
            }
        };
        self.take_back(id, change, RevertMode::File, Some(file.path), yes, question)
            .await
    }

    async fn rollback(&mut self, name: &str, change: &str, yes: bool) -> Result<(), Error> {
        let id = self.folder(name).await?.id;
        let (_, entry, _) = self.entry_files(&id, change).await?;
        if entry.gap_after {
            return failed("この時点は復元できません");
        }
        let at = text::time(entry.at_ms);
        let question = Question {
            title: Box::new(move |n| format!("{at} の時点の {n} 件を復元しますか？")),
            done: "復元しました",
            nothing: "戻せるファイルがありません",
            deletes: false,
        };
        self.take_back(id, change, RevertMode::Point, None, yes, question)
            .await
    }

    async fn versions(
        &mut self,
        name: &str,
        path: Option<&str>,
        before: Option<String>,
    ) -> Result<(), Error> {
        let id = self.folder(name).await?.id;
        let Some(path) = path else {
            let value = self.call(Request::Files { id }).await?;
            let files: Vec<ListedFile> = parsed(&value)?;
            self.print(&value)?;
            if files.is_empty() {
                return self.say("ファイルはありません");
            }
            return self.say_all(files.iter().map(|file| {
                let deleted = if file.deleted { "  削除" } else { "" };
                format!(
                    "{}  {}  {}{deleted}",
                    text::time(file.at_ms),
                    text::who(&file.who, "共有から"),
                    shown(&file.path)
                )
            }));
        };
        let request = Request::Versions {
            id,
            path: path.to_owned(),
            before,
        };
        let value = self.call(request).await?;
        let page: Versions = parsed(&value)?;
        self.print(&value)?;
        if page.versions.is_empty() {
            return self.say("版はありません");
        }
        self.say_all(page.versions.iter().map(|v| {
            let size = v.size.map_or_else(|| "削除".to_owned(), text::size);
            let current = if v.current { "  現在" } else { "" };
            format!(
                "{}  {}  {}  {size}{current}",
                shown(&v.version),
                text::time(v.at_ms),
                text::who(&v.who, "共有から")
            )
        }))?;
        match &page.next {
            Some(next) => self.say(format!("続き: --before {}", shown(next))),
            None => Ok(()),
        }
    }

    async fn restore(&mut self, name: &str, path: &str, version: &str) -> Result<(), Error> {
        let id = self.folder(name).await?.id;
        let request = Request::Versions {
            id: id.clone(),
            path: path.to_owned(),
            before: None,
        };
        let page: Versions = self.get(request).await?;
        // The current file as it is now; none: it is deleted
        let current = page
            .versions
            .into_iter()
            .find(|v| v.current && v.size.is_some())
            .map(|v| v.version);
        if current.as_deref() == Some(version) {
            return failed("現在の版です");
        }
        self.call(Request::Restore {
            id,
            path: path.to_owned(),
            version: version.to_owned(),
            current_version: current,
        })
        .await?;
        self.done("戻しました")
    }

    async fn exclude(&mut self, name: &str, action: Option<&ExcludeAction>) -> Result<(), Error> {
        let folder = self.folder(name).await?;
        if folder.app_settings {
            return failed("アプリの設定は対象外を指定できません");
        }
        let id = folder.id;
        let edit = match action {
            None => None,
            Some(ExcludeAction::Add { lines }) => Some(ExcludeEdit::Add {
                lines: lines.clone(),
            }),
            Some(ExcludeAction::Remove { lines }) => Some(ExcludeEdit::Remove {
                lines: lines.clone(),
            }),
            Some(ExcludeAction::Set { file }) => Some(ExcludeEdit::Set {
                lines: self.lines_of(file)?,
            }),
            Some(ExcludeAction::Reset) => Some(ExcludeEdit::Reset),
        };
        let saved = edit.is_some();
        let request = match edit {
            Some(edit) => Request::EditExcludes { id, edit },
            None => Request::Excludes { id },
        };
        let value = self.call(request).await?;
        let lists: ExcludeLists = parsed(&value)?;
        self.print(&value)?;
        if saved {
            self.say("保存しました")?;
        }
        if lists.list.is_empty() {
            self.say("指定はありません")?;
        }
        self.say_all(lists.list.iter().map(|line| shown(line)))?;
        // This device's own lines stop nobody else
        let conditional = Condition::parse("this").is_some_and(|this| {
            conditions::has_conditions(&conditions::split_off(&lists.list, &this).0)
        });
        if !lists.outdated.is_empty() && (!saved || conditional) {
            let devices = shown(&lists.outdated.join(", "));
            self.say(format!(
                "更新前のデバイス: {devices}（条件の保存で同期停止）"
            ))?;
        }
        Ok(())
    }

    /// The lines of a list in a file, or of the input for `-`.
    fn lines_of(&mut self, file: &str) -> Result<Vec<String>, Error> {
        let text = if file == "-" {
            let mut text = String::new();
            self.input.read_to_string(&mut text)?;
            text
        } else {
            fs::read_to_string(file)?
        };
        Ok(text.lines().map(str::to_owned).collect())
    }
}

/// What is asked before taking back, and what is said of it.
struct Question {
    /// With the number of files.
    title: Box<dyn Fn(u64) -> String>,
    done: &'static str,
    nothing: &'static str,
    /// The title already says that it deletes.
    deletes: bool,
}

fn file_of(files: Vec<ChangedFile>, path: &str) -> Result<ChangedFile, Error> {
    files
        .into_iter()
        .find(|f| !f.dir && f.path == path)
        .ok_or_else(|| Error::Failed(format!("履歴にファイルがありません: {}", shown(path))))
}

fn differ(side: Side) -> Differ {
    match side {
        Side::Download => Differ::Download,
        Side::Upload => Differ::Upload,
    }
}
