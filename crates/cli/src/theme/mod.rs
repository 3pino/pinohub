//! `3pino-works theme`: the files the apps read. They are written through `theme-store`, as the theme page of an app
//! writes them, and a theme is checked inside a running app.

pub mod args;

#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use dev_ipc::{default_endpoint, request_at, DevError, DevPayload, DevRequest, Endpoint};
use serde::Deserialize;
use theme_store::{Change, Scope, Store, ThemeState, WorksHome};

use self::args::{Action, Choice, ThemeArgs};
use crate::args::DevApp;
use crate::dev;
use crate::output::{escape_human, escape_human_multiline};

const GUIDE: &str = include_str!("guide.txt");
const TOKENS: &str = include_str!(concat!(env!("OUT_DIR"), "/tokens.css"));
const CHECK: &str = include_str!("check.js");
const CHECK_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug)]
enum Error {
    Failed(String),
    App(DevApp, DevError),
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// What `check.js` returns.
#[derive(Debug, Deserialize)]
struct Report {
    variables: usize,
    /// Declared in the file, but lost to a syntax error.
    unread: Vec<String>,
    unknown: Vec<String>,
    invalid: Vec<Invalid>,
}

#[derive(Debug, Deserialize)]
struct Invalid {
    name: String,
    value: String,
    kind: String,
}

type Find<'a> = &'a dyn Fn(DevApp) -> Result<Endpoint, DevError>;

pub async fn run(args: &ThemeArgs, stdout: &mut impl Write, stderr: &mut impl Write) -> u8 {
    // The guide needs no folder of its own
    let shared = match (&args.action, WorksHome::resolve()) {
        (_, Ok(home)) => home.shared(),
        (Action::Guide, Err(_)) => Default::default(),
        (_, Err(e)) => {
            let _ = writeln!(stderr, "error: {e}");
            return 1;
        }
    };
    let find = |app: DevApp| default_endpoint(app.id());
    run_at(&args.action, &shared, &find, stdout, stderr).await
}

async fn run_at(
    action: &Action,
    shared: &Path,
    find: Find<'_>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> u8 {
    let result = match action {
        Action::Guide => guide(stdout),
        Action::List => list(shared, stdout),
        Action::On(choice) => choose(shared, choice, true, stdout),
        Action::Off(choice) => choose(shared, choice, false, stdout),
        Action::Follow { app } => follow(shared, *app, stdout),
        Action::Check { name, app } => check(shared, name, *app, find, stdout).await,
    };
    match result {
        Ok(code) => code,
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(Error::Io(e)) => {
            let _ = writeln!(stderr, "error: cannot read or write: {e}");
            1
        }
        Err(Error::Failed(message)) => {
            let _ = writeln!(stderr, "error: {}", escape_human_multiline(&message));
            1
        }
        Err(Error::App(app, e)) => dev::report_dev_error(app, e, stderr),
    }
}

fn guide(stdout: &mut impl Write) -> Result<u8, Error> {
    write!(stdout, "{GUIDE}{TOKENS}")?;
    Ok(0)
}

fn unreadable(store: &Store) -> Error {
    // The store's own messages are those of the screen, in Japanese
    Error::Failed(format!(
        "cannot read the themes: check {} and {}",
        store.settings_path().display(),
        store.themes_dir().display()
    ))
}

fn read(store: &Store) -> Result<ThemeState, Error> {
    let state = store.state();
    match state.error {
        Some(_) => Err(unreadable(store)),
        None => Ok(state),
    }
}

fn own_apps(store: &Store) -> Result<Vec<String>, Error> {
    store.apps_with_own().map_err(|_| unreadable(store))
}

fn no_theme(store: &Store, name: &str) -> Error {
    Error::Failed(format!(
        "there is no theme \"{name}\" in {} (see `3pino-works theme list`)",
        store.themes_dir().display()
    ))
}

fn names(list: &[String], missing: &[String]) -> String {
    if list.is_empty() {
        return "none".to_owned();
    }
    let shown = list.iter().map(|name| {
        let gone = if missing.contains(name) {
            " (no file)"
        } else {
            ""
        };
        format!("{}{gone}", escape_human(name))
    });
    shown.collect::<Vec<_>>().join(", ")
}

fn list(shared: &Path, stdout: &mut impl Write) -> Result<u8, Error> {
    // No app has the empty id, so this one follows all apps
    let everyone = Store::new(shared.to_owned(), "");
    let state = read(&everyone)?;
    writeln!(stdout, "all apps: {}", names(&state.all, &state.missing))?;
    let mut on = state.all.clone();
    for app in own_apps(&everyone)? {
        let state = read(&Store::new(shared.to_owned(), &app))?;
        let own = state.own.unwrap_or_default();
        writeln!(
            stdout,
            "{} (its own): {}",
            escape_human(&app),
            names(&own, &state.missing)
        )?;
        on.extend(own);
    }
    let off: Vec<String> = state
        .themes
        .into_iter()
        .filter(|name| !on.contains(name))
        .collect();
    writeln!(stdout, "not on: {}", names(&off, &state.missing))?;
    writeln!(
        stdout,
        "Themes apply from left to right, and a later one wins. Folder: {}",
        everyone.themes_dir().display()
    )?;
    Ok(0)
}

fn choose(
    shared: &Path,
    choice: &Choice,
    on: bool,
    stdout: &mut impl Write,
) -> Result<u8, Error> {
    let name = choice.name.strip_suffix(".css").unwrap_or(&choice.name);
    let app = choice.app.map(DevApp::id);
    let store = Store::new(shared.to_owned(), app.unwrap_or_default());
    let before = read(&store)?;
    let listed = |state: &ThemeState| match app {
        Some(_) => state.own.clone().unwrap_or_else(|| state.all.clone()),
        None => state.all.clone(),
    };
    // A theme whose file is gone can still be turned off, as on the theme page
    let there = if on {
        store.file_of(name).is_some()
    } else {
        before.themes.iter().any(|theme| theme == name)
    };
    if !there {
        return Err(no_theme(&store, name));
    }
    let was_on = listed(&before).iter().any(|theme| theme == name);
    if was_on != on {
        let scope = if app.is_some() {
            Scope::Own
        } else {
            Scope::All
        };
        let change = Change::Set {
            scope,
            theme: name.to_owned(),
            on,
        };
        store.change(&change).map_err(|_| {
            Error::Failed(format!("cannot save {}", store.settings_path().display()))
        })?;
    }
    let after = read(&store)?;
    let list = listed(&after);
    let who = app.unwrap_or("all apps");
    let already = if was_on == on { "already " } else { "" };
    let word = if on { "on" } else { "off" };
    let shown = escape_human(name);
    writeln!(stdout, "{shown} is {already}{word} for {who}")?;
    writeln!(stdout, "{who}: {}", names(&list, &after.missing))?;
    if before.own.is_none() && after.own.is_some() {
        writeln!(
            stdout,
            "note: {who} has themes of its own now; changes for all apps no longer reach it \
             (`3pino-works theme follow {who}` undoes this)"
        )?;
    }
    if let Some(at) = list.iter().position(|theme| theme == name) {
        if on && at + 1 < list.len() {
            writeln!(
                stdout,
                "note: after {shown} come {}, which win where both set a variable",
                names(&list[at + 1..], &[])
            )?;
        }
    }
    if app.is_none() {
        for other in own_apps(&store)? {
            let state = read(&Store::new(shared.to_owned(), &other))?;
            if state.own.iter().flatten().any(|theme| theme == name) != on {
                let what = if on { "does not use" } else { "still uses" };
                let other = escape_human(&other);
                writeln!(
                    stdout,
                    "note: {other} has themes of its own and {what} {shown} (--app {other})"
                )?;
            }
        }
    }
    Ok(0)
}

fn follow(shared: &Path, app: DevApp, stdout: &mut impl Write) -> Result<u8, Error> {
    let app = app.id();
    let store = Store::new(shared.to_owned(), app);
    let already = read(&store)?.own.is_none();
    if !already {
        store.change(&Change::Same { same: true }).map_err(|_| {
            Error::Failed(format!("cannot save {}", store.settings_path().display()))
        })?;
    }
    let after = read(&store)?;
    let word = if already { "already follows" } else { "follows" };
    writeln!(stdout, "{app} {word} all apps")?;
    writeln!(stdout, "{app}: {}", names(&after.all, &after.missing))?;
    Ok(0)
}

async fn check(
    shared: &Path,
    name: &str,
    app: DevApp,
    find: Find<'_>,
    stdout: &mut impl Write,
) -> Result<u8, Error> {
    let name = name.strip_suffix(".css").unwrap_or(name);
    let store = Store::new(shared.to_owned(), app.id());
    let state = read(&store)?;
    let path = store.file_of(name).ok_or_else(|| no_theme(&store, name))?;
    let css = std::fs::read_to_string(path)?;
    let request = DevRequest::Eval {
        code: format!("const css = {};\n{CHECK}", serde_json::Value::String(css)),
        timeout_ms: CHECK_TIMEOUT_MS,
    };
    let failed = |e| Error::App(app, e);
    let endpoint = find(app).map_err(failed)?;
    let timeout = Duration::from_millis(CHECK_TIMEOUT_MS) + dev::MARGIN;
    let report = match request_at(&endpoint, &request, timeout)
        .await
        .map_err(failed)?
    {
        DevPayload::Eval(result) if !result.truncated => {
            serde_json::from_value::<Report>(result.value).ok()
        }
        _ => None,
    };
    let who = app.display_name();
    let report = report.ok_or_else(|| Error::Failed(format!("{who} gave no usable answer")))?;

    // One mistake, however many declarations it takes with it
    if !report.unread.is_empty() {
        writeln!(
            stdout,
            "error: not read: {} (a bracket or a semicolon may be missing where the first of these is)",
            names(&report.unread, &[])
        )?;
    }
    for Invalid { name, value, kind } in &report.invalid {
        writeln!(
            stdout,
            "error: {}: {} is not a {}",
            escape_human(name),
            escape_human(value),
            escape_human(kind)
        )?;
    }
    for unknown in &report.unknown {
        writeln!(
            stdout,
            "warning: {}: {who} does not use this variable",
            escape_human(unknown)
        )?;
    }
    let mut warnings = report.unknown.len();
    if report.variables == 0 {
        warnings += 1;
        writeln!(
            stdout,
            "warning: no variable is set (the rules may be commented out, or broken)"
        )?;
    }
    let errors = usize::from(!report.unread.is_empty()) + report.invalid.len();
    let shown = escape_human(name);
    writeln!(
        stdout,
        "{shown} in {who}: variables set {}, errors {errors}, warnings {warnings}",
        report.variables
    )?;
    if !state.applied.iter().any(|theme| theme == name) {
        writeln!(
            stdout,
            "note: {shown} is not on for {} (`3pino-works theme on`)",
            app.id()
        )?;
    }
    Ok(u8::from(errors > 0))
}
