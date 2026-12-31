//! `3pino-works sync …`: asks the running Pinohub (crates/sync-ipc) and shows its answers. Everything is done by the
//! app, as for its screen. What the screen asks about, and what starts a synchronisation, is shown first and done
//! after `y`; where nobody can answer, only with `--yes`. Where a value is missing or names nothing, what can be given
//! is shown, so that the next command can be told without the screen.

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
    Version, Versions, View,
};
use self::text::{plural, shown};
use crate::output;

/// The names of the app settings as a `<FOLDER>`; the second is the one the screen shows.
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
/// The states of the app settings from which they are started again.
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
            Self::NotRunning => Some("Pinohub is not running".to_owned()),
            Self::Failed(message) | Self::Usage(message) => Some(message.clone()),
            Self::Incomplete => None,
            Self::Io(e) => Some(format!("cannot read or write: {e}")),
        }
    }

    /// With a line on where the value which was given can be read from.
    fn with_hint(self, hint: &str) -> Self {
        match self {
            Self::Failed(message) => Self::Failed(format!("{message}\n{hint}")),
            other => other,
        }
    }
}

fn failed<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Failed(message.into()))
}

fn usage<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Usage(message.into()))
}

fn parsed<T: DeserializeOwned>(value: &Value) -> Result<T, Error> {
    T::deserialize(value).map_err(|_| Error::Failed("cannot read Pinohub's answer".to_owned()))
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
            let _ = writeln!(err, "error: {}", shown(&e.to_string()));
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
                let _ = writeln!(session.err, "error: {message}");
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

/// A command which takes a folder of this device, for what is said when its name is missing or wrong.
struct Needs {
    /// What stands before the folder in an example, and what after it.
    command: &'static str,
    rest: String,
    /// The app settings can be given.
    app_settings: bool,
}

impl Needs {
    fn new(command: &'static str) -> Self {
        Self {
            command,
            rest: String::new(),
            app_settings: true,
        }
    }

    fn example(&self, folder: &str) -> String {
        format!("3pino-works sync {} {folder}{}", self.command, self.rest)
    }
}

/// A value as it is typed in a command line.
fn word(value: &str) -> String {
    let value = shown(value);
    let plain = |c: char| c.is_alphanumeric() || "._-/~:@+=,".contains(c);
    if !value.is_empty() && value.chars().all(plain) {
        value
    } else if value.contains(['"', '$', '`', '\\']) {
        format!("'{}'", value.replace('\'', "'\\''"))
    } else {
        format!("\"{value}\"")
    }
}

/// What to type for each of `folders` (name, place of the share): the name, or the place where the name would not
/// tell it.
fn typed(folders: &[(&str, &str)]) -> Vec<String> {
    let of = |(name, path): &(&str, &str)| {
        let one = folders.iter().filter(|other| other.0 == *name).count() == 1;
        if one && !APP_SETTINGS.contains(name) && !name.starts_with('-') {
            word(name)
        } else {
            word(&format!("public/{path}"))
        }
    };
    folders.iter().map(of).collect()
}

/// What is wrong, what can be typed with a word about each, and a command to type.
fn guide(said: &str, title: &str, choices: &[(String, String)], example: &str) -> String {
    let mut lines = vec![said.to_owned(), title.to_owned()];
    lines.extend(choices.iter().map(|(word, note)| {
        if note.is_empty() {
            format!("  {word}")
        } else {
            format!("  {word}  {note}")
        }
    }));
    lines.push(format!("Example: {example}"));
    lines.join("\n")
}

/// The folders of this device which a command takes, with how each stands.
fn folders_here(view: &View, app_settings: bool) -> Vec<(String, String)> {
    let state = |f: &Folder| text::state(&f.state, f.app_settings).to_owned();
    let mut choices = Vec::new();
    if app_settings {
        let found = view.folders.iter().find(|f| f.app_settings);
        choices.extend(found.map(|f| (APP_SETTINGS[0].to_owned(), state(f))));
    }
    let folders: Vec<&Folder> = view.folders.iter().filter(|f| !f.app_settings).collect();
    let names: Vec<(&str, &str)> = folders
        .iter()
        .map(|f| (f.name.as_str(), f.path.as_str()))
        .collect();
    choices.extend(
        typed(&names)
            .into_iter()
            .zip(folders.into_iter().map(state)),
    );
    choices
}

/// [`guide`] for a command which takes a folder of this device.
fn choose_here(said: &str, view: &View, needs: &Needs) -> String {
    let choices = folders_here(view, needs.app_settings);
    match choices.first() {
        Some((first, _)) => guide(
            said,
            "Folders on this device:",
            &choices,
            &needs.example(first),
        ),
        None => format!(
            "{said}\nThere is no folder on this device. See: 3pino-works sync list\n\
             Example: 3pino-works sync add <PATH>"
        ),
    }
}

/// The folders which `download` takes.
fn folders_elsewhere(listed: &Listed) -> Vec<(String, String)> {
    let folders: Vec<&ServerFolder> = others(listed).collect();
    let names: Vec<(&str, &str)> = folders
        .iter()
        .map(|f| (f.name.as_str(), f.path.as_str()))
        .collect();
    let notes = folders.iter().map(|f| text::files(f.files, f.bytes));
    typed(&names).into_iter().zip(notes).collect()
}

/// Every folder which `show` takes.
fn all_folders(listed: &Listed) -> Vec<(String, String)> {
    let here: Vec<&Folder> = listed
        .view
        .folders
        .iter()
        .filter(|f| !f.app_settings)
        .collect();
    let elsewhere: Vec<&ServerFolder> = others(listed).collect();
    let names: Vec<(&str, &str)> = here
        .iter()
        .map(|f| (f.name.as_str(), f.path.as_str()))
        .chain(elsewhere.iter().map(|f| (f.name.as_str(), f.path.as_str())))
        .collect();
    let notes = here
        .iter()
        .map(|f| text::state(&f.state, false).to_owned())
        .chain(elsewhere.iter().map(|_| "not on this device".to_owned()));
    let mut choices = vec![(APP_SETTINGS[0].to_owned(), String::new())];
    choices.extend(typed(&names).into_iter().zip(notes));
    choices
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
            let paths: Vec<String> = many
                .iter()
                .map(|f| word(&format!("public/{}", of(f).1)))
                .collect();
            failed(format!(
                "several folders are named {}; give one of: {}",
                word(name),
                paths.join(", ")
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
        path = fs::canonicalize(&path).map_err(|_| Error::Failed("no such folder".into()))?;
    }
    Ok(path.components().collect())
}

fn text_of(path: &Path) -> Result<String, Error> {
    match path.to_str() {
        Some(path) => Ok(path.to_owned()),
        None => failed("the folder name has characters which cannot be used"),
    }
}

fn side(content: &Option<Content>) -> Option<pinohub_sync_ipc::Content> {
    content.as_ref().map(|c| pinohub_sync_ipc::Content {
        hash: c.hash.clone(),
        size: c.size,
    })
}

fn entry_line(entry: &Entry) -> (String, String) {
    let note = format!(
        "{}  {}  {}  {}",
        text::time(entry.at_ms),
        text::who(&entry.who),
        text::entry_counts(&entry.counts),
        text::entry_title(entry)
    );
    (word(&entry.id), note)
}

fn version_line(version: &Version) -> (String, String) {
    let size = version
        .size
        .map_or_else(|| "deleted".to_owned(), text::size);
    let current = if version.current { "  current" } else { "" };
    let note = format!(
        "{}  {}  {size}{current}",
        text::time(version.at_ms),
        text::who(&version.who)
    );
    (word(&version.version), note)
}

fn file_line(file: &ListedFile) -> (String, String) {
    let deleted = if file.deleted { "  deleted" } else { "" };
    let note = format!(
        "{}  {}{deleted}",
        text::time(file.at_ms),
        text::who(&file.who)
    );
    (word(&file.path), note)
}

fn conflict_line(conflict: &Conflict) -> (String, String) {
    let note = format!(
        "{}  {}  ID {}",
        text::time(conflict.at_ms),
        text::who(&conflict.who),
        shown(&conflict.id)
    );
    (word(&conflict.path), note)
}

impl Session<'_> {
    async fn execute(&mut self, action: Option<&Action>) -> Result<(), Error> {
        let Some(action) = action else {
            return self.list().await;
        };
        match action {
            Action::List => self.list().await,
            Action::Show(f) => self.show(f.folder.as_deref()).await,
            Action::Add(args) => self.add(args).await,
            Action::Download(args) => self.download(args).await,
            Action::AppSettings(args) => self.app_settings(args).await,
            Action::Now { folder } => self.now(folder.as_deref()).await,
            Action::Pause(f) => self.set_paused(f.folder.as_deref(), true).await,
            Action::Resume(f) => self.set_paused(f.folder.as_deref(), false).await,
            Action::Remove {
                folder,
                all,
                confirm,
            } => {
                self.remove(folder.folder.as_deref(), *all, confirm.yes)
                    .await
            }
            Action::Policy { folder, policy } => {
                self.policy(folder.folder.as_deref(), *policy).await
            }
            Action::Confirm {
                folder,
                action,
                confirm,
            } => {
                self.confirm(folder.folder.as_deref(), *action, confirm.yes)
                    .await
            }
            Action::Conflicts { folder, file } => {
                self.conflicts(folder.folder.as_deref(), file.as_deref())
                    .await
            }
            Action::Resolve {
                folder,
                file,
                choice,
            } => {
                self.resolve(folder.folder.as_deref(), file.as_deref(), *choice)
                    .await
            }
            Action::Problems(f) => self.problems(f.folder.as_deref()).await,
            Action::History {
                folder,
                entry,
                file,
                before,
            } => {
                let name = folder.folder.as_deref();
                self.history(name, entry.as_deref(), file.as_deref(), before.clone())
                    .await
            }
            Action::Undo {
                folder,
                entry,
                file,
                confirm,
            } => {
                let name = folder.folder.as_deref();
                self.undo(name, entry.as_deref(), file.as_deref(), confirm.yes)
                    .await
            }
            Action::Rollback {
                folder,
                entry,
                confirm,
            } => {
                let name = folder.folder.as_deref();
                self.rollback(name, entry.as_deref(), confirm.yes).await
            }
            Action::Versions {
                folder,
                file,
                before,
            } => {
                let name = folder.folder.as_deref();
                self.versions(name, file.as_deref(), before.clone()).await
            }
            Action::Restore {
                folder,
                file,
                version,
            } => {
                let name = folder.folder.as_deref();
                self.restore(name, file.as_deref(), version.as_deref())
                    .await
            }
            Action::Exclude { folder, action } => {
                self.exclude(folder.folder.as_deref(), action.as_ref())
                    .await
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
            Err(CallError::NoAnswer(_)) => failed("Pinohub did not answer"),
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
            return failed("cannot read the sync settings");
        }
        Ok((value, listed))
    }

    /// The folder of this device which was named.
    async fn folder(&mut self, name: Option<&str>, needs: &Needs) -> Result<Folder, Error> {
        let (_, listed) = self.listed(false).await?;
        let Some(name) = name else {
            return usage(choose_here("give a folder", &listed.view, needs));
        };
        if let Some(found) = local(&listed.view, name)? {
            return Ok(found.clone());
        }
        if APP_SETTINGS.contains(&name) {
            return failed(
                "app-settings is not on this device\nStart it with: 3pino-works sync app-settings",
            );
        }
        let (_, all) = self.listed(true).await?;
        if pick(others(&all), name, |f| (&f.name, &f.path))?.is_some() {
            let name = word(name);
            failed(format!(
                "{name} is not on this device\nGet it with: 3pino-works sync download {name}"
            ))
        } else {
            let said = format!("no folder named {}", word(name));
            failed(choose_here(&said, &listed.view, needs))
        }
    }

    /// Whether what was shown is to be done. `question` is asked before `[y/N]`; empty when the lines shown ask.
    fn agreed(&mut self, question: &str, yes: bool) -> Result<bool, Error> {
        if yes {
            return Ok(true);
        }
        if !self.interactive {
            writeln!(self.err, "Add --yes to run it")?;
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
        writeln!(self.err, "Cancelled")?;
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

    /// What the server answered about its folders, when it did not give them.
    fn say_server(&mut self, listed: &Listed) -> Result<(), Error> {
        let state = listed.server.as_ref().map(|s| s.state.as_str());
        match state.and_then(text::server_state) {
            Some(state) => self.say(format!("Server: {state}")),
            None => Ok(()),
        }
    }

    async fn list(&mut self) -> Result<(), Error> {
        let (value, listed) = self.listed(true).await?;
        let mut all = value["view"].clone();
        all["server"] = value["server"].clone();
        self.print(&all)?;
        self.say_server(&listed)?;
        let server = listed.server.as_ref();
        // The app settings first, as on the screen
        match listed.view.folders.iter().find(|f| f.app_settings) {
            Some(folder) => self.say_all(text::folder(folder))?,
            None if server.is_some_and(|s| s.app_settings.is_some()) => {
                self.say("app-settings: not on this device")?;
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
            self.say("No sync folders")?;
        }
        Ok(())
    }

    async fn show(&mut self, name: Option<&str>) -> Result<(), Error> {
        let (value, listed) = self.listed(true).await?;
        let Some(name) = name else {
            return self.show_all(&value, &listed).await;
        };
        let described = if APP_SETTINGS.contains(&name) {
            match listed.view.folders.iter().find(|f| f.app_settings) {
                Some(folder) => self.show_here(&value, &listed, folder).await?,
                None => self.show_no_app_settings(&value, &listed)?,
            }
        } else if let Some(folder) = local(&listed.view, name)? {
            self.show_here(&value, &listed, folder).await?
        } else if let Some(remote) = pick(others(&listed), name, |f| (&f.name, &f.path))? {
            self.show_elsewhere(&value, &listed, remote)?
        } else {
            let said = format!("no folder named {}", word(name));
            let example = "3pino-works sync show app-settings";
            return failed(guide(&said, "Folders:", &all_folders(&listed), example));
        };
        self.print(&described)
    }

    /// Every folder, in the order of the list.
    async fn show_all(&mut self, value: &Value, listed: &Listed) -> Result<(), Error> {
        self.say_server(listed)?;
        let mut all = Vec::new();
        let server = listed.server.as_ref();
        match listed.view.folders.iter().find(|f| f.app_settings) {
            Some(folder) => all.push(self.show_here(value, listed, folder).await?),
            None if server.is_some_and(|s| s.app_settings.is_some()) => {
                all.push(self.show_no_app_settings(value, listed)?);
            }
            None => {}
        }
        for folder in listed.view.folders.iter().filter(|f| !f.app_settings) {
            if !all.is_empty() {
                self.say("")?;
            }
            all.push(self.show_here(value, listed, folder).await?);
        }
        for remote in others(listed) {
            if !all.is_empty() {
                self.say("")?;
            }
            all.push(self.show_elsewhere(value, listed, remote)?);
        }
        if all.is_empty() {
            self.say("No sync folders")?;
        }
        self.print(&json!({ "folders": all }))
    }

    /// Says how a folder of this device stands, and returns it as JSON.
    async fn show_here(
        &mut self,
        value: &Value,
        listed: &Listed,
        folder: &Folder,
    ) -> Result<Value, Error> {
        let server = listed.server.as_ref();
        let me = server.map_or("", |s| s.me.as_str());
        let remote = if folder.app_settings {
            server.and_then(|s| s.app_settings.as_ref()?.folder.as_ref())
        } else {
            server.and_then(|s| s.folders.iter().find(|f| f.id == folder.id))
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
        self.say_all(text::folder(folder))?;
        if let Some(waiting) = &folder.confirm {
            let what = text::confirm(waiting, folder.app_settings);
            self.say(format!("  Needs confirmation: {what}"))?;
            if waiting.rolled_back {
                self.say("  The server is back in an earlier state")?;
            }
        }
        if folder.watch_failed {
            self.say("  Changes can take up to 10 minutes to be sent")?;
        }
        self.say(format!(
            "  On conflict: {}",
            text::policy(folder.policy.as_deref())
        ))?;
        if let Some(excluded) = &excluded {
            self.say(format!("  Excluded: {}", plural(excluded.files, "file")))?;
        }
        if let Some(remote) = remote {
            self.say_devices(&remote.devices, me)?;
        }
        let mut raw = value["view"]["folders"].as_array().into_iter().flatten();
        Ok(json!({
            "folder": raw.find(|f| f["id"] == folder.id.as_str()),
            "devices": remote.map(|r| &r.devices),
            "excluded": excluded.as_ref().map(|e| e.files),
        }))
    }

    /// The app settings are always in the list: also before any device has started them.
    fn show_no_app_settings(&mut self, value: &Value, listed: &Listed) -> Result<Value, Error> {
        let server = listed.server.as_ref();
        self.say("app-settings: not on this device")?;
        if let Some(remote) = server.and_then(|s| s.app_settings.as_ref()?.folder.as_ref()) {
            let me = server.map_or("", |s| s.me.as_str());
            self.say_devices(&remote.devices, me)?;
        }
        let raw = &value["server"]["appSettings"]["folder"];
        Ok(json!({ "folder": null, "server": raw }))
    }

    /// A folder which this device does not have.
    fn show_elsewhere(
        &mut self,
        value: &Value,
        listed: &Listed,
        remote: &ServerFolder,
    ) -> Result<Value, Error> {
        let me = listed.server.as_ref().map_or("", |s| s.me.as_str());
        self.say_all(text::remote_folder(remote))?;
        self.say(format!(
            "  Files: {}",
            text::files(remote.files, remote.bytes)
        ))?;
        self.say_devices(&remote.devices, me)?;
        let mut folders = value["server"]["folders"].as_array().into_iter().flatten();
        let raw = folders.find(|f| f["id"] == remote.id.as_str());
        Ok(json!({ "folder": null, "server": raw }))
    }

    fn say_devices(
        &mut self,
        devices: &[pinohub_sync_ipc::protocol::Device],
        me: &str,
    ) -> Result<(), Error> {
        if devices.is_empty() {
            return Ok(());
        }
        self.say("  Devices")?;
        // This device's first
        let mine = devices.iter().filter(|d| d.id == me);
        for device in mine.chain(devices.iter().filter(|d| d.id != me)) {
            self.say(format!("    {}", text::device(device, me)))?;
        }
        Ok(())
    }

    async fn add(&mut self, args: &AddArgs) -> Result<(), Error> {
        let Some(given) = &args.path else {
            return usage("give the folder on this device\nExample: 3pino-works sync add ~/notes");
        };
        let root = folder_path(given)?;
        if !root.is_dir() {
            return failed(format!(
                "no such folder: {}",
                shown(&root.to_string_lossy())
            ));
        }
        // A new folder is named on the share as it is here
        let path = match &args.share {
            Some(share) => share_path(share).to_owned(),
            None => match root.file_name() {
                Some(name) => text_of(Path::new(name))?,
                None => return usage("give --share <SHARE_PATH>"),
            },
        };
        let root = text_of(&root)?;
        self.start(root, path, &args.start, "Start syncing?", "Sync started")
            .await
    }

    async fn download(&mut self, args: &DownloadArgs) -> Result<(), Error> {
        let name = args.folder.folder.as_deref();
        if name.is_some_and(|name| APP_SETTINGS.contains(&name)) {
            return usage("app-settings is started with: 3pino-works sync app-settings");
        }
        let (_, listed) = self.listed(true).await?;
        if let Some(state) = listed
            .server
            .as_ref()
            .and_then(|s| text::server_state(&s.state))
        {
            return failed(state);
        }
        let choose = |said: &str| {
            let choices = folders_elsewhere(&listed);
            match choices.first() {
                Some((first, _)) => guide(
                    said,
                    "Folders not on this device:",
                    &choices,
                    &format!("3pino-works sync download {first}"),
                ),
                None => format!("{said}\nEvery folder of the share is on this device"),
            }
        };
        let Some(name) = name else {
            return usage(choose("give a folder"));
        };
        let Some(remote) = pick(others(&listed), name, |f| (&f.name, &f.path))? else {
            return if local(&listed.view, name)?.is_some() {
                failed(format!("{} is already on this device", word(name)))
            } else {
                failed(choose(&format!("no folder named {}", word(name))))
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
        self.start(root, path, &args.start, "Download?", "Download started")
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
                "Download: {}",
                text::files(check.remote_only, check.remote_only_bytes)
            ))?;
            if check.local_only > 0 {
                self.say(format!(
                    "Upload: {}",
                    text::files(check.local_only, check.local_only_bytes)
                ))?;
            }
        } else {
            self.say(format!(
                "Upload: {}",
                text::files(check.local_files, check.local_bytes)
            ))?;
            if check.remote_known && check.remote_files > 0 {
                self.say(format!(
                    "On the share: {}",
                    text::files(check.remote_files, check.remote_bytes)
                ))?;
            }
        }
        if check.unsyncable > 0 {
            self.say(format!("Cannot sync: {}", plural(check.unsyncable, "file")))?;
        }
        self.say(format!("Excluded: {}", plural(check.excluded, "file")))?;
        if check.different > 0 {
            self.say(format!("Different: {}", plural(check.different, "file")))?;
            self.say_all(
                check
                    .different_paths
                    .iter()
                    .map(|p| format!("  {}", shown(p))),
            )?;
        }
        if !check.tools.is_empty() {
            self.say(format!(
                "This folder is synced by {}",
                shown(&check.tools.join(", "))
            ))?;
        }
        if check.different > 0 && start.differ.is_none() {
            self.print(&preview)?;
            return usage("some files differ; give --differ download or --differ upload");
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
            return failed("the share has files too; run the command again to see them");
        }
        self.done(started)
    }

    async fn app_settings(&mut self, args: &AppSettingsArgs) -> Result<(), Error> {
        let (_, listed) = self.listed(false).await?;
        let here = listed.view.folders.iter().find(|f| f.app_settings);
        if here.is_some_and(|f| !LOST.contains(&f.state.as_str())) {
            return failed("already added");
        }
        let value = self.call(Request::AppSettingsCheck).await?;
        let check: AppSettingsCheck = parsed(&value)?;
        let preview = json!({ "check": value });
        self.say("app-settings")?;
        let differs = check.exists && !check.different_paths.is_empty();
        if !check.exists {
            self.say("The settings of this device will be used on your other devices")?;
        } else if !differs {
            self.say("The settings of your other devices will be used")?;
        } else {
            let count = check.different_paths.len() as u64;
            self.say(format!(
                "Different: {}. The replaced content stays as earlier versions",
                plural(count, "file")
            ))?;
            self.say_all(
                check
                    .different_paths
                    .iter()
                    .map(|p| format!("  {}", shown(p))),
            )?;
        }
        if check.download > 0 {
            self.say(format!("Download: {}", plural(check.download, "file")))?;
        }
        if check.upload > 0 {
            self.say(format!("Upload: {}", plural(check.upload, "file")))?;
        }
        self.say_all(text::outdated(&check.outdated))?;
        if !check.tools.is_empty() {
            self.say(format!(
                "This folder is synced by {}",
                shown(&check.tools.join(", "))
            ))?;
        }
        if differs && args.differ.is_none() {
            self.print(&preview)?;
            return usage("some files differ; give --differ download or --differ upload");
        }
        self.ask("Start syncing?", args.confirm.yes, preview)?;
        let choice = check
            .exists
            .then(|| args.differ.map_or(Differ::Download, differ));
        let started: bool = self.get(Request::AppSettingsStart { choice }).await?;
        if !started {
            return failed("another device has started it; run the command again");
        }
        self.done("Sync started")
    }

    async fn now(&mut self, name: Option<&str>) -> Result<(), Error> {
        let id = match name {
            Some(name) => Some(self.folder(Some(name), &Needs::new("now")).await?.id),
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
            self.say("No sync folders")?;
        }
        if synced {
            Ok(())
        } else {
            Err(Error::Incomplete)
        }
    }

    async fn set_paused(&mut self, name: Option<&str>, paused: bool) -> Result<(), Error> {
        let needs = Needs::new(if paused { "pause" } else { "resume" });
        let id = self.folder(name, &needs).await?.id;
        self.call(Request::SetPaused { id, paused }).await?;
        self.done(if paused { "Paused" } else { "Resumed" })
    }

    async fn remove(&mut self, name: Option<&str>, all: bool, yes: bool) -> Result<(), Error> {
        let needs = Needs {
            app_settings: false,
            ..Needs::new("remove")
        };
        let folder = self.folder(name, &needs).await?;
        if folder.app_settings {
            return failed("app-settings cannot be removed");
        }
        let (question, body) = if all {
            (
                "Remove from all devices?",
                "The files on every device and on the share are kept.",
            )
        } else {
            ("Remove from this device?", "The files are kept.")
        };
        self.say(format!("{}: {question}", shown(&folder.name)))?;
        self.say(body)?;
        let preview = json!({ "name": folder.name, "path": folder.path, "all": all });
        self.ask("", yes, preview)?;
        let id = folder.id;
        self.call(Request::Remove { id, all }).await?;
        self.done("Removed")
    }

    async fn policy(&mut self, name: Option<&str>, policy: Option<Policy>) -> Result<(), Error> {
        let id = self.folder(name, &Needs::new("policy")).await?.id;
        match policy {
            Some(policy) => {
                let (policy, named) = match policy {
                    Policy::Manual => (ConflictPolicy::Manual, "manual"),
                    Policy::Latest => (ConflictPolicy::Latest, "latest"),
                };
                self.call(Request::SetPolicy { id, policy }).await?;
                self.done(&format!("On conflict: {}", text::policy(Some(named))))
            }
            None => {
                // The server is asked: the setting is the folder's on the server
                let (_, listed) = self.listed(true).await?;
                let folder = listed.view.folders.iter().find(|f| f.id == id);
                let policy = folder.and_then(|f| f.policy.as_deref());
                self.print(&json!({ "policy": policy }))?;
                self.say(format!("On conflict: {}", text::policy(policy)))
            }
        }
    }

    async fn confirm(
        &mut self,
        name: Option<&str>,
        action: Option<ConfirmAction>,
        yes: bool,
    ) -> Result<(), Error> {
        let folder = self.folder(name, &Needs::new("confirm")).await?;
        let Some(waiting) = folder.confirm else {
            let none = "no change needs confirmation";
            return if action.is_some() {
                failed(none)
            } else {
                self.print(&json!({ "confirm": null }))?;
                self.say("No change needs confirmation")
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
        let title = if folder.app_settings {
            APP_SETTINGS[0].to_owned()
        } else {
            shown(&folder.name)
        };
        let what = text::confirm(&waiting, folder.app_settings);
        self.say(format!("{title}: {what}"))?;
        if waiting.rolled_back {
            self.say("The server is back in an earlier state")?;
        }
        self.say_all(files.iter().map(|file| {
            let action = if file.deleted { "deleted" } else { "changed" };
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
                self.ask("Apply?", yes, preview)?;
                self.call(Request::Approve { id, token }).await?;
                self.done("Applying")
            }
            Some(ConfirmAction::Undo) => {
                // As on the screen: bringing back deleted files only takes nothing away, and is not asked
                if waiting.changed > 0 || waiting.added > 0 {
                    let side = if folder.app_settings {
                        "server"
                    } else {
                        "share"
                    };
                    if waiting.changed > 0 {
                        self.say(match waiting.source.as_str() {
                            "this" => {
                                "The files on this device go back to their former content.".into()
                            }
                            "server" => {
                                "The content of this device also goes to the other devices.".into()
                            }
                            _ => {
                                format!("The files on the {side} go back to their former content.")
                            }
                        })?;
                    }
                    if waiting.added > 0 {
                        self.say(format!(
                            "Added files are deleted from the {side}: {}. The history can bring them back.",
                            waiting.added
                        ))?;
                    }
                    let question = if waiting.changed > 0 {
                        format!("Undo {}?", plural(waiting.changed, "change"))
                    } else {
                        "Undo?".into()
                    };
                    self.ask(&question, yes, preview)?;
                }
                let complete: bool = self.get(Request::Revert { id, token }).await?;
                self.done(if complete { "Undone" } else { "Undoing" })
            }
        }
    }

    async fn all_conflicts(&mut self, id: &str) -> Result<Vec<Conflict>, Error> {
        self.get(Request::Conflicts { id: id.to_owned() }).await
    }

    /// The conflicts of a folder which `file` names: by the file, or by the conflict's id.
    async fn conflicts_of(
        &mut self,
        id: &str,
        file: &str,
        command: &str,
    ) -> Result<Vec<Conflict>, Error> {
        let all = self.all_conflicts(id).await?;
        let (found, others): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|c| c.id == file || c.path == file);
        if found.is_empty() {
            let said = format!("no conflict for {}", word(file));
            let choices: Vec<_> = others.iter().map(conflict_line).collect();
            return match choices.first() {
                Some((first, _)) => failed(guide(
                    &said,
                    "Conflicts:",
                    &choices,
                    &format!("3pino-works sync {command} {first}"),
                )),
                None => failed(format!("{said}: the folder has no conflicts")),
            };
        }
        Ok(found)
    }

    async fn conflicts(&mut self, name: Option<&str>, file: Option<&str>) -> Result<(), Error> {
        let id = self.folder(name, &Needs::new("conflicts")).await?.id;
        let Some(file) = file else {
            let value = self.call(Request::Conflicts { id }).await?;
            let conflicts: Vec<Conflict> = parsed(&value)?;
            self.print(&value)?;
            if conflicts.is_empty() {
                return self.say("No conflicts");
            }
            return self.say_all(conflicts.iter().map(|c| {
                format!(
                    "{}  {}  {}  {}",
                    shown(&c.id),
                    text::time(c.at_ms),
                    text::who(&c.who),
                    shown(&c.path)
                )
            }));
        };
        let command = format!("conflicts {}", word(name.unwrap_or_default()));
        let found = self.conflicts_of(&id, file, &command).await?;
        let details = self.say_conflicts(&id, found).await?;
        self.print(&Value::Array(details))
    }

    /// Says what both sides of each conflict hold, and returns them as JSON.
    async fn say_conflicts(
        &mut self,
        id: &str,
        conflicts: Vec<Conflict>,
    ) -> Result<Vec<Value>, Error> {
        let mut details = Vec::new();
        for conflict in conflicts {
            let request = Request::Conflict {
                id: id.to_owned(),
                conflict: conflict.id,
            };
            details.push(self.call(request).await?);
        }
        for value in &details {
            let detail: ConflictDetail = parsed(value)?;
            self.say(format!("{}  {}", shown(&detail.path), shown(&detail.id)))?;
            let line = |side: &ConflictSide| {
                let mine = if side.who.this_device {
                    " (this device)"
                } else {
                    ""
                };
                format!(
                    "{}{mine}, {}, {}",
                    text::who(&side.who),
                    text::time(side.time_ms),
                    text::size(side.size)
                )
            };
            let current = detail.current.as_ref();
            self.say(format!(
                "  current: {}",
                current.map_or_else(|| "deleted".to_owned(), line)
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
        Ok(details)
    }

    async fn resolve(
        &mut self,
        name: Option<&str>,
        file: Option<&str>,
        keep: Option<Keep>,
    ) -> Result<(), Error> {
        let folder = self.folder(name, &Needs::new("resolve")).await?;
        let command = format!("resolve {}", word(name.unwrap_or_default()));
        let Some(file) = file else {
            let choices: Vec<_> = self
                .all_conflicts(&folder.id)
                .await?
                .iter()
                .map(conflict_line)
                .collect();
            return usage(match choices.first() {
                Some((first, _)) => guide(
                    "give a file",
                    "Conflicts:",
                    &choices,
                    &format!("3pino-works sync {command} {first}"),
                ),
                None => "give a file: the folder has no conflicts".to_owned(),
            });
        };
        let found = self.conflicts_of(&folder.id, file, &command).await?;
        let Some(keep) = keep else {
            let one = found.first().map_or_else(String::new, |c| {
                word(if found.len() == 1 { file } else { &c.id })
            });
            self.say_conflicts(&folder.id, found).await?;
            return usage(format!(
                "give what to keep: current, other or both\nExample: 3pino-works sync {command} {one} current"
            ));
        };
        let [conflict] = found.as_slice() else {
            let choices: Vec<_> = found
                .iter()
                .map(|c| {
                    let note = format!("{}  {}", text::time(c.at_ms), text::who(&c.who));
                    (word(&c.id), note)
                })
                .collect();
            let first = choices.first().map_or("", |(id, _)| id.as_str());
            return failed(guide(
                "the file has several conflicts; give an ID",
                "Conflicts:",
                &choices,
                &format!("3pino-works sync {command} {first} current"),
            ));
        };
        let request = Request::Conflict {
            id: folder.id.clone(),
            conflict: conflict.id.clone(),
        };
        let detail: ConflictDetail = self.get(request).await?;
        let current = detail.current.as_ref();
        // The names of the screen's buttons
        let device = |side: &ConflictSide| text::who(&side.who);
        let same = current.is_some_and(|current| device(current) == device(&detail.kept));
        let named = |side: &ConflictSide, otherwise: &str| {
            if same {
                otherwise.to_owned()
            } else if side.who.device.is_empty() {
                "the share's version".to_owned()
            } else {
                format!("the version of {}", shown(&side.who.device))
            }
        };
        let (choice, message) = match keep {
            Keep::Current => (
                Choice::Current,
                current.map_or_else(
                    || "Kept the deletion".to_owned(),
                    |side| format!("Kept {}", named(side, "the current version")),
                ),
            ),
            Keep::Other => (
                Choice::Conflict,
                format!("Kept {}", named(&detail.kept, "the other version")),
            ),
            Keep::Both => {
                // A copy of an app's settings would be read by nothing
                if current.is_none() || folder.app_settings {
                    return failed("both cannot be kept here");
                }
                (Choice::Both, "Kept both".to_owned())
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

    async fn problems(&mut self, name: Option<&str>) -> Result<(), Error> {
        let id = self.folder(name, &Needs::new("problems")).await?.id;
        let value = self.call(Request::Problems { id }).await?;
        let problems: Vec<Problem> = parsed(&value)?;
        self.print(&value)?;
        if problems.is_empty() {
            return self.say("No files are kept from syncing");
        }
        self.say_all(
            problems
                .iter()
                .map(|p| format!("{}: {}", shown(&p.path), text::problem(&p.kind))),
        )
    }

    async fn history(
        &mut self,
        name: Option<&str>,
        entry: Option<&str>,
        file: Option<&str>,
        before: Option<String>,
    ) -> Result<(), Error> {
        let folder = self.folder(name, &Needs::new("history")).await?;
        let command = format!("history {}", word(name.unwrap_or_default()));
        let listed_by = format!("Changes are listed by: 3pino-works sync {command}");
        match (entry, file) {
            (None, _) => {}
            (Some(entry), None) => {
                return self
                    .entry(&folder, entry)
                    .await
                    .map_err(|e| e.with_hint(&listed_by));
            }
            (Some(entry), Some(file)) => {
                return self
                    .difference(&folder, entry, file, &command)
                    .await
                    .map_err(|e| e.with_hint(&listed_by));
            }
        }
        let id = folder.id.clone();
        let value = self.call(Request::History { id, before }).await?;
        let history: History = parsed(&value)?;
        self.print(&value)?;
        if history.changes.is_empty() {
            return self.say("No changes");
        }
        self.say_all(history.changes.iter().map(|entry| {
            let (id, note) = entry_line(entry);
            format!("{id}  {note}")
        }))?;
        match &history.next {
            Some(next) => self.say(format!(
                "More: 3pino-works sync {command} --before {}",
                word(next)
            )),
            None => Ok(()),
        }
    }

    /// The newest changes, for a command which was given none.
    async fn choose_entry(&mut self, id: &str, name: &str, command: &str) -> Result<Error, Error> {
        let request = Request::History {
            id: id.to_owned(),
            before: None,
        };
        let history: History = self.get(request).await?;
        let choices: Vec<_> = history.changes.iter().map(entry_line).collect();
        let said = "give a change by its ID";
        let Some((first, _)) = choices.first() else {
            return Ok(Error::Usage(format!("{said}: there are no changes")));
        };
        let example = format!("3pino-works sync {command} {name} {first}");
        let mut message = guide(said, "Changes:", &choices, &example);
        if let Some(next) = &history.next {
            message.push_str(&format!(
                "\nMore: 3pino-works sync history {name} --before {}",
                word(next)
            ));
        }
        Ok(Error::Usage(message))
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
            text::who(&entry.who)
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

    /// `command`: the `history` command of the folder, as typed.
    async fn difference(
        &mut self,
        folder: &Folder,
        change: &str,
        path: &str,
        command: &str,
    ) -> Result<(), Error> {
        let (_, _, files) = self.entry_files(&folder.id, change).await?;
        let file = file_of(files, path, &format!("{command} {}", word(change)))?;
        let heading = format!("{}  {}", text::action(file.action), shown(&file.path));
        // A move without a new content has nothing to compare
        if file.before.as_ref().map(|c| &c.hash) == file.after.as_ref().map(|c| &c.hash) {
            self.print(&json!({ "file": file, "compare": null }))?;
            self.say(heading)?;
            return self.say("The content is the same");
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
                for (name, content) in [("before", &file.before), ("after", &file.after)] {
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
            self.say(format!("Files to be deleted: {}", counted.removed))?;
        }
        if counted.later > 0 {
            self.say("There are later changes.")?;
        }
        if counted.skipped > 0 {
            self.say(format!("Left out as changed later: {}", counted.skipped))?;
        }
        self.ask("", yes, json!({ "counted": value }))?;
        let result: RevertResponse = self.get(request(false)).await?;
        if result.failed > 0 {
            return failed(format!(
                "could not bring back {}",
                plural(result.failed, "file")
            ));
        }
        self.done(question.done)
    }

    async fn undo(
        &mut self,
        name: Option<&str>,
        change: Option<&str>,
        path: Option<&str>,
        yes: bool,
    ) -> Result<(), Error> {
        let id = self.folder(name, &Needs::new("undo")).await?.id;
        let name = word(name.unwrap_or_default());
        let Some(change) = change else {
            return Err(self.choose_entry(&id, &name, "undo").await?);
        };
        let listed_by = format!("Changes are listed by: 3pino-works sync history {name}");
        let (_, entry, files) = self
            .entry_files(&id, change)
            .await
            .map_err(|e| e.with_hint(&listed_by))?;
        let Some(path) = path else {
            let at = text::time(entry.at_ms);
            let question = Question {
                title: Box::new(move |n| format!("Undo {} of {at}?", plural(n, "change"))),
                done: "Undone",
                nothing: "no file can be brought back",
                deletes: false,
            };
            return self
                .take_back(id, change, RevertMode::Undo, None, yes, question)
                .await;
        };
        let file = file_of(files, path, &format!("undo {name} {}", word(change)))?;
        // One which came and went within the entry has nothing to go back to: it is in its versions
        if file.before.is_none() && file.after.is_none() {
            return failed("no file can be brought back");
        }
        let added = file.action == FileAction::Added;
        let file_name = shown(file.path.rsplit('/').next().unwrap_or(&file.path));
        let question = if added {
            Question {
                title: Box::new(move |_| format!("Delete {file_name}?")),
                done: "Deleted",
                nothing: "no file to delete",
                deletes: true,
            }
        } else {
            Question {
                title: Box::new(move |_| format!("Restore {file_name}?")),
                done: "Restored",
                nothing: "no file can be brought back",
                deletes: false,
            }
        };
        self.take_back(id, change, RevertMode::File, Some(file.path), yes, question)
            .await
    }

    async fn rollback(
        &mut self,
        name: Option<&str>,
        change: Option<&str>,
        yes: bool,
    ) -> Result<(), Error> {
        let id = self.folder(name, &Needs::new("rollback")).await?.id;
        let name = word(name.unwrap_or_default());
        let Some(change) = change else {
            return Err(self.choose_entry(&id, &name, "rollback").await?);
        };
        let listed_by = format!("Changes are listed by: 3pino-works sync history {name}");
        let (_, entry, _) = self
            .entry_files(&id, change)
            .await
            .map_err(|e| e.with_hint(&listed_by))?;
        if entry.gap_after {
            return failed("this point cannot be restored");
        }
        let at = text::time(entry.at_ms);
        let question = Question {
            title: Box::new(move |n| format!("Restore {} to {at}?", plural(n, "file"))),
            done: "Restored",
            nothing: "no file can be brought back",
            deletes: false,
        };
        self.take_back(id, change, RevertMode::Point, None, yes, question)
            .await
    }

    /// The files of a folder, for a command which was given none.
    async fn choose_file(&mut self, id: &str, command: &str) -> Result<Error, Error> {
        let files: Vec<ListedFile> = self.get(Request::Files { id: id.to_owned() }).await?;
        let choices: Vec<_> = files.iter().map(file_line).collect();
        Ok(Error::Usage(match choices.first() {
            Some((first, _)) => guide(
                "give a file",
                "Files:",
                &choices,
                &format!("3pino-works sync {command} {first}"),
            ),
            None => "give a file: the folder has no files".to_owned(),
        }))
    }

    async fn versions(
        &mut self,
        name: Option<&str>,
        path: Option<&str>,
        before: Option<String>,
    ) -> Result<(), Error> {
        let id = self.folder(name, &Needs::new("versions")).await?.id;
        let command = format!("versions {}", word(name.unwrap_or_default()));
        let Some(path) = path else {
            if before.is_some() {
                return Err(self.choose_file(&id, &command).await?);
            }
            let value = self.call(Request::Files { id }).await?;
            let files: Vec<ListedFile> = parsed(&value)?;
            self.print(&value)?;
            if files.is_empty() {
                return self.say("No files");
            }
            return self.say_all(files.iter().map(|file| {
                let deleted = if file.deleted { "  deleted" } else { "" };
                format!(
                    "{}  {}  {}{deleted}",
                    text::time(file.at_ms),
                    text::who(&file.who),
                    shown(&file.path)
                )
            }));
        };
        let listed_by = format!("Files are listed by: 3pino-works sync {command}");
        let request = Request::Versions {
            id,
            path: path.to_owned(),
            before,
        };
        let value = self
            .call(request)
            .await
            .map_err(|e| e.with_hint(&listed_by))?;
        let page: Versions = parsed(&value)?;
        self.print(&value)?;
        if page.versions.is_empty() {
            self.say("No versions")?;
            return self.say(listed_by);
        }
        self.say_all(page.versions.iter().map(|v| {
            let (id, note) = version_line(v);
            format!("{id}  {note}")
        }))?;
        match &page.next {
            Some(next) => self.say(format!(
                "More: 3pino-works sync {command} {} --before {}",
                word(path),
                word(next)
            )),
            None => Ok(()),
        }
    }

    async fn restore(
        &mut self,
        name: Option<&str>,
        path: Option<&str>,
        version: Option<&str>,
    ) -> Result<(), Error> {
        let id = self.folder(name, &Needs::new("restore")).await?.id;
        let name = word(name.unwrap_or_default());
        let command = format!("restore {name}");
        let Some(path) = path else {
            return Err(self.choose_file(&id, &command).await?);
        };
        let listed_by = format!("Files are listed by: 3pino-works sync versions {name}");
        let request = |before| Request::Versions {
            id: id.clone(),
            path: path.to_owned(),
            before,
        };
        let mut page: Versions = self
            .get(request(None))
            .await
            .map_err(|e| e.with_hint(&listed_by))?;
        if page.versions.is_empty() {
            return failed(format!("no versions of {}\n{listed_by}", word(path)));
        }
        let example = format!("3pino-works sync {command} {}", word(path));
        let choose = |said: &str, versions: &[Version]| {
            let choices: Vec<_> = versions.iter().map(version_line).collect();
            // one which would change something
            let other = versions.iter().find(|v| !v.current && v.size.is_some());
            let other = other.or_else(|| versions.first());
            let other = other.map_or_else(String::new, |v| word(&v.version));
            guide(said, "Versions:", &choices, &format!("{example} {other}"))
        };
        let Some(version) = version else {
            return usage(choose("give a version by its ID", &page.versions));
        };
        // The current file as it is now; none: it is deleted
        let current = page
            .versions
            .iter()
            .find(|v| v.current && v.size.is_some())
            .map(|v| v.version.clone());
        if current.as_deref() == Some(version) {
            return failed("this is the current version");
        }
        let newest = page.versions.clone();
        while !page.versions.iter().any(|v| v.version == version) {
            let Some(next) = page.next else {
                let said = format!("no version {}", word(version));
                return failed(choose(&said, &newest));
            };
            page = self.get(request(Some(next))).await?;
        }
        self.call(Request::Restore {
            id,
            path: path.to_owned(),
            version: version.to_owned(),
            current_version: current,
        })
        .await?;
        self.done("Restored")
    }

    async fn exclude(
        &mut self,
        name: Option<&str>,
        action: Option<&ExcludeAction>,
    ) -> Result<(), Error> {
        let rest = match action {
            None => String::new(),
            Some(ExcludeAction::Add { lines }) => words(" add", lines),
            Some(ExcludeAction::Remove { lines }) => words(" remove", lines),
            Some(ExcludeAction::Set { file }) => words(" set", file.as_slice()),
            Some(ExcludeAction::Reset) => " reset".to_owned(),
        };
        let needs = Needs {
            app_settings: false,
            rest,
            ..Needs::new("exclude")
        };
        let folder = self.folder(name, &needs).await?;
        if folder.app_settings {
            return failed("app-settings has no exclusions");
        }
        let id = folder.id;
        let command = format!(
            "3pino-works sync exclude {}",
            word(name.unwrap_or_default())
        );
        let edit = match action {
            None => None,
            Some(ExcludeAction::Add { lines }) => {
                if lines.is_empty() {
                    return usage(format!(
                        "give the patterns to add, written as on the screen\n\
                         Example: {command} add photos/ \"android: videos/\""
                    ));
                }
                Some(ExcludeEdit::Add {
                    lines: lines.clone(),
                })
            }
            Some(ExcludeAction::Remove { lines }) => {
                if lines.is_empty() {
                    let lists: ExcludeLists = self.get(Request::Excludes { id }).await?;
                    let choices: Vec<_> = lists
                        .list
                        .iter()
                        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
                        .map(|line| (word(line.trim()), String::new()))
                        .collect();
                    return usage(match choices.first() {
                        Some((first, _)) => guide(
                            "give the lines to remove",
                            "Lines:",
                            &choices,
                            &format!("{command} remove {first}"),
                        ),
                        None => "give the lines to remove: there are none".to_owned(),
                    });
                }
                Some(ExcludeEdit::Remove {
                    lines: lines.clone(),
                })
            }
            Some(ExcludeAction::Set { file }) => {
                let Some(file) = file else {
                    return usage(format!(
                        "give a file with the whole list, or - to read it from the input\n\
                         Example: {command} set list.txt"
                    ));
                };
                Some(ExcludeEdit::Set {
                    lines: self.lines_of(file)?,
                })
            }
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
            self.say("Saved")?;
        }
        if lists.list.is_empty() {
            self.say("No exclusions")?;
        }
        self.say_all(lists.list.iter().map(|line| shown(line)))?;
        // This device's own lines stop nobody else
        let conditional = Condition::parse("this").is_some_and(|this| {
            conditions::has_conditions(&conditions::split_off(&lists.list, &this).0)
        });
        if !lists.outdated.is_empty() && (!saved || conditional) {
            let devices = shown(&lists.outdated.join(", "));
            self.say(format!(
                "Devices to update: {devices} (saving a condition stops their sync)"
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

/// `verb` and what was given after it, as typed.
fn words(verb: &str, given: &[String]) -> String {
    let given = given.iter().map(|value| format!(" {}", word(value)));
    std::iter::once(verb.to_owned()).chain(given).collect()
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

/// The file of an entry at `path`; otherwise the error lists those it has, for `command`.
fn file_of(files: Vec<ChangedFile>, path: &str, command: &str) -> Result<ChangedFile, Error> {
    let (found, others): (Vec<_>, Vec<_>) = files
        .into_iter()
        .filter(|f| !f.dir)
        .partition(|f| f.path == path);
    if let Some(found) = found.into_iter().next() {
        return Ok(found);
    }
    let said = format!("the change has no file {}", word(path));
    let choices: Vec<_> = others
        .iter()
        .map(|f| (word(&f.path), text::action(f.action).to_owned()))
        .collect();
    match choices.first() {
        Some((first, _)) => failed(guide(
            &said,
            "Files of the change:",
            &choices,
            &format!("3pino-works sync {command} {first}"),
        )),
        None => failed(said),
    }
}

fn differ(side: Side) -> Differ {
    match side {
        Side::Download => Differ::Download,
        Side::Upload => Differ::Upload,
    }
}
