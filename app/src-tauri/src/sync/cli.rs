//! What `3pino-works sync` asks (crates/sync-ipc), answered with the same calls as the screen's (`pc`). The screen's
//! rule that only a picked folder is taken does not apply: the user names the folder, and the host refuses the places
//! it refuses for the screen too. The command speaks English: what is refused is said so (`english`).

use std::collections::BTreeSet;
use std::path::Path;

use pinohub_sync_core::protocol::exclude::conditions::{self, Problem, Rule};
use pinohub_sync_core::protocol::path as names;
use pinohub_sync_core::JoinChoice;
use pinohub_sync_ipc::{Content, Differ, Endpoint, ExcludeEdit, Request, Response, Server};
use serde::Serialize;
use serde_json::Value;

use super::english::english;
use super::host::{self, Chosen, ExcludeLists, Mistake, SideRef, SyncHost};

/// Listens at `endpoint` (inside a tokio runtime) until what is returned is dropped.
pub(super) fn serve(
    host: SyncHost,
    endpoint: Endpoint,
) -> Result<Server, pinohub_sync_ipc::DevError> {
    pinohub_sync_ipc::serve(endpoint, move |request| {
        let host = host.clone();
        async move {
            // The host's calls block
            tauri::async_runtime::spawn_blocking(move || match run(&host, request) {
                Ok(value) => Response::Ok(value),
                Err(e) => Response::Error(e),
            })
            .await
            .unwrap_or_else(|e| Response::Error(e.to_string()))
        }
    })
}

/// Listens for `3pino-works sync` for as long as Pinohub runs.
pub(super) fn listen(host: SyncHost) {
    tauri::async_runtime::spawn(async move {
        match pinohub_sync_ipc::endpoint().and_then(|endpoint| serve(host, endpoint)) {
            // dropping it would stop listening
            Ok(_server) => std::future::pending::<()>().await,
            Err(e) => {
                crate::diag::warn("sync", &format!("cannot listen for the commands: {e}"));
            }
        }
    });
}

fn value(v: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

fn join(choice: Differ) -> JoinChoice {
    match choice {
        Differ::Download => JoinChoice::Download,
        Differ::Upload => JoinChoice::Upload,
    }
}

fn side(content: Content) -> SideRef {
    SideRef {
        hash: content.hash,
        size: content.size,
    }
}

/// A path the CLI names: relative to the app's own folder it would mean another place.
fn absolute(root: &str) -> Result<(), String> {
    if Path::new(root).is_absolute() {
        Ok(())
    } else {
        Err("no such folder".into())
    }
}

fn said(mistake: &Mistake) -> String {
    let Mistake::Condition(problem) = mistake else {
        return "invalid pattern".into();
    };
    match problem {
        Problem::UnknownCondition(word) => format!("unknown condition \"{word}\""),
        Problem::DeviceName(name) => format!("invalid device name \"@{name}\""),
        Problem::EmptyBlock => "a condition without indented lines".into(),
        Problem::Indented => "an indented line outside a condition".into(),
        Problem::Nested => "a condition inside an indented block".into(),
        Problem::Colon => "\":\" cannot be used in a name".into(),
        Problem::NoSpace => "a space is needed after \":\"".into(),
        Problem::FullWidthColon => "full-width colon; use \":\"".into(),
        Problem::NothingToBringBack => "\"!\" has nothing to bring back".into(),
    }
}

/// Refuses lines the screen would not save.
fn check_lines(list: &[String]) -> Result<(), String> {
    let mistakes = host::mistaken(list);
    if mistakes.is_empty() {
        return Ok(());
    }
    let lines: Vec<String> = mistakes
        .iter()
        .map(|(line, mistake)| format!("line {line}: {}", said(mistake)))
        .collect();
    Err(lines.join("\n"))
}

/// The one pattern of a line, with its condition; None: a comment, a blank line or a condition alone.
fn rule(line: &str) -> Option<Rule> {
    conditions::rules(&[line]).into_iter().next()
}

/// The lines of `list` which say the same as `wanted`.
fn same_as(list: &[String], wanted: &Rule) -> BTreeSet<usize> {
    conditions::rules(list)
        .into_iter()
        .filter(|rule| {
            let condition = match (&rule.condition, &wanted.condition) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same(b),
                _ => false,
            };
            condition && rule.pattern == wanted.pattern
        })
        .map(|rule| rule.index)
        .collect()
}

/// `list` with `lines` added, each into the block of its condition; what it has already is not added.
fn added(list: &[String], lines: &[String]) -> Vec<String> {
    let mut list = list.to_vec();
    for line in lines {
        match rule(line) {
            Some(rule) if same_as(&list, &rule).is_empty() => {
                conditions::add(&mut list, rule.condition.as_ref(), &rule.pattern);
            }
            Some(_) => {}
            None => list.push(line.clone()),
        }
    }
    list
}

/// `list` without `lines`; an error for one it does not have.
fn removed(list: &[String], lines: &[String]) -> Result<Vec<String>, String> {
    let mut list = list.to_vec();
    for line in lines {
        let found = rule(line).map(|rule| same_as(&list, &rule));
        let Some(found) = found.filter(|found| !found.is_empty()) else {
            return Err(format!("no such line: {line}"));
        };
        conditions::remove(&mut list, &found);
    }
    Ok(list)
}

fn edited(lists: &ExcludeLists, edit: ExcludeEdit) -> Result<Vec<String>, String> {
    Ok(match edit {
        ExcludeEdit::Add { lines } => added(&lists.list, &lines),
        ExcludeEdit::Remove { lines } => removed(&lists.list, &lines)?,
        ExcludeEdit::Set { mut lines } => {
            while lines.last().is_some_and(|line| line.trim().is_empty()) {
                lines.pop();
            }
            lines
        }
        ExcludeEdit::Reset => lists.defaults.clone(),
    })
}

/// What a folder being added leaves out with `lines` added. `id`: the server folder, if there is one.
fn chosen(host: &SyncHost, id: Option<&str>, lines: &[String]) -> Result<Chosen, String> {
    if lines.is_empty() {
        return Ok(Chosen::default());
    }
    let lists = host.excludes(id, None)?;
    let list = added(&lists.list, lines);
    check_lines(&list)?;
    host.parted(&list, &lists.list)
}

#[derive(Serialize)]
struct Checked {
    #[serde(flatten)]
    check: host::Check,
    all: Option<Vec<String>>,
    here: Vec<String>,
}

pub(super) fn run(host: &SyncHost, request: Request) -> Result<Value, String> {
    answer(host, request).map_err(|e| english(&e))
}

fn answer(host: &SyncHost, request: Request) -> Result<Value, String> {
    match request {
        Request::List { server } => {
            // Asked first: the view then has what the server says of the folders
            let server = server.then(|| host.server());
            value(serde_json::json!({ "view": host.view(), "server": server }))
        }
        Request::DefaultFolder { name } => {
            names::check_name(&name).map_err(|_| "give the path to download to")?;
            let dir = dirs::document_dir().ok_or("give the path to download to")?;
            value(dir.join(name).display().to_string())
        }
        Request::Check {
            root,
            path,
            exclude,
        } => {
            absolute(&root)?;
            check_lines(&exclude)?;
            let mut check = host.check_with(&root, &path, &Chosen::default())?;
            let chosen = chosen(host, check.id.as_deref(), &exclude)?;
            if chosen != Chosen::default() {
                check = host.check_with(&root, &path, &chosen)?;
            }
            value(Checked {
                check,
                all: chosen.all,
                here: chosen.here,
            })
        }
        Request::Add {
            root,
            path,
            all,
            here,
            if_empty,
            choice,
        } => {
            absolute(&root)?;
            let chosen = Chosen { all, here };
            let added = host.add_with(&root, &path, if_empty, choice.map(join), chosen);
            if added.is_err() {
                // As when the screen's add is left: nothing stays registered for it
                host.cancel_add();
            }
            value(added?)
        }
        Request::AppSettingsCheck => value(host.check_app_settings()?),
        Request::AppSettingsStart { choice } => value(host.start_app_settings(choice.map(join))?),
        Request::Now { id } => {
            if let Some(id) = &id {
                let view = host.view();
                let folder = view.folders.iter().find(|folder| &folder.id == id);
                match folder {
                    Some(folder) if folder.removing => {
                        return Err("the folder is being removed".into())
                    }
                    Some(folder) if folder.paused => return Err("the folder is paused".into()),
                    _ => {}
                }
                host.root_of(id)?;
            }
            host.sync_and_wait(id.as_deref());
            value(host.view())
        }
        Request::SetPaused { id, paused } => {
            host.set_paused(&id, paused)?;
            value(host.view())
        }
        Request::SetPolicy { id, policy } => {
            host.set_policy(&id, policy)?;
            Ok(Value::Null)
        }
        Request::Affected { id, token } => value(host.affected(&id, &token)?),
        Request::Approve { id, token } => {
            host.approve(&id, &token)?;
            Ok(Value::Null)
        }
        Request::Revert { id, token } => value(host.revert(&id, &token)?),
        Request::Remove { id, all } => {
            if all {
                host.remove_all(&id)?;
            } else {
                // Answered once the running cycle has ended and the folder is off the list
                host.remove(&id)?.join().map_err(|_| "cannot remove")?;
            }
            Ok(Value::Null)
        }
        Request::Excluded { id } => value(host.excluded(&id)?),
        Request::Excludes { id } => value(host.excludes(Some(&id), None)?),
        Request::EditExcludes { id, edit } => {
            // the lines which are given are checked alone first: their line numbers are the user's
            if let ExcludeEdit::Add { lines } = &edit {
                check_lines(lines)?;
            }
            let lists = host.excludes(Some(&id), None)?;
            let list = edited(&lists, edit)?;
            check_lines(&list)?;
            host.set_excludes(&id, &list, &lists.list)?;
            // The devices which a condition stops are told as they were before it was written
            let mut saved = host.excludes(Some(&id), None)?;
            saved.outdated = lists.outdated;
            value(saved)
        }
        Request::Problems { id } => value(host.problems(&id)?),
        Request::Conflicts { id } => value(host.conflicts(&id)?),
        Request::Conflict { id, conflict } => value(host.conflict(&id, &conflict)?),
        Request::Resolve {
            id,
            conflict,
            choice,
            current_version,
        } => {
            host.resolve(&id, &conflict, choice, current_version)?;
            Ok(Value::Null)
        }
        Request::History { id, before } => value(host.changes(&id, before.as_deref())?),
        Request::Change { id, change, after } => {
            value(host.change(&id, &change, after.as_deref())?)
        }
        Request::Compare {
            id,
            path,
            before,
            after,
        } => value(host.compare(&id, &path, before.map(side), after.map(side))?),
        Request::TakeBack {
            id,
            change,
            mode,
            path,
            preview,
        } => value(host.revert_change(&id, &change, mode, path, preview)?),
        Request::Files { id } => value(host.listed_files(&id)?),
        Request::Versions { id, path, before } => {
            value(host.versions(&id, &path, before.as_deref())?)
        }
        Request::Restore {
            id,
            path,
            version,
            current_version,
        } => {
            host.restore(&id, &path, &version, current_version)?;
            Ok(Value::Null)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn lines_are_added_and_removed_by_what_they_say() {
        let list = owned(&["# kept", "*.tmp", "android: videos/", "this:", "  big/"]);
        let lines = owned(&["*.tmp", "android: photos/", "this: more/", "*.log"]);
        let next = added(&list, &lines);
        assert_eq!(
            next,
            owned(&[
                "# kept",
                "*.tmp",
                "android: videos/",
                "this:",
                "  big/",
                "android: photos/",
                "this: more/",
                "*.log",
            ])
        );
        let next = removed(&next, &owned(&["this: big/", "this: more/", "*.tmp"])).unwrap();
        assert_eq!(
            next,
            owned(&["# kept", "android: videos/", "android: photos/", "*.log"])
        );
        assert_eq!(
            removed(&next, &owned(&["videos/"])).unwrap_err(),
            "no such line: videos/"
        );
        assert_eq!(
            check_lines(&owned(&["ok/", "nothing: a"])).unwrap_err(),
            "line 2: unknown condition \"nothing\""
        );
    }
}
