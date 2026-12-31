//! What the screen says (app/src/lib/sync.ts), in English, for lines of a terminal.

use pinohub_sync_ipc::protocol::{ChangeCounts, ChangeKind, Device, DeviceStatus, FileAction};
use similar::{ChangeTag, TextDiff};

use super::model::{Confirm, Entry, Folder, ServerFolder, Who};
use crate::output;

/// A value of another device or of the server in a line: nothing in it may move the cursor or start a line.
pub fn shown(value: &str) -> String {
    output::escape_human_multiline(value).replace('\n', "\\n")
}

/// `1 file`, `2 files`.
pub fn plural(count: u64, one: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {one}{s}")
}

pub fn time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| "unknown".to_owned(),
        |at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

pub fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1} {}", units[unit])
    } else {
        format!("{} {}", value.round(), units[unit])
    }
}

/// How many files and how large.
pub fn files(count: u64, bytes: u64) -> String {
    format!("{}, {}", plural(count, "file"), size(bytes))
}

pub fn state(state: &str, app_settings: bool) -> &str {
    match state {
        "up_to_date" => "up to date",
        "syncing" => "syncing",
        "paused" => "paused",
        "pausing" => "pausing",
        "reverting" => "undoing",
        "confirm" => "needs confirmation",
        "offline" => "cannot connect",
        "no_server" => "no server set",
        "local_missing" => "the folder on this device is missing",
        // The app settings are in no folder of the share
        "remote_missing" if app_settings => "the folder on the server is missing",
        "remote_missing" => "the folder on the share is missing",
        "server_changed" => "the server has changed",
        "disk_full" => "not enough space",
        "update_required" => "update required",
        "unsupported" => "not supported by the server",
        "failed" => "sync error",
        "removing" => "removing",
        other => other,
    }
}

/// What the server answered about its folders, unless it gave them.
pub fn server_state(state: &str) -> Option<&str> {
    match state {
        "ok" => None,
        "unset" => Some("no server set"),
        "unsupported" => Some("the server does not support this"),
        "update_required" => Some("update required"),
        "offline" => Some("cannot connect"),
        other => Some(other),
    }
}

/// With the word which `policy` takes.
pub fn policy(policy: Option<&str>) -> &str {
    match policy {
        Some("latest") => "latest (the newest content wins)",
        Some(_) => "manual (choose by hand)",
        None => "unknown",
    }
}

/// The apps whose settings are left alone here.
pub fn outdated(apps: &[String]) -> Vec<String> {
    // Its files have not moved yet, which it does when opened after signing in anew
    let unmoved = |app: &str| app == "kakiume-layout";
    let older: Vec<&str> = apps
        .iter()
        .filter(|app| !unmoved(app))
        .map(|app| match app.as_str() {
            "fixplor" => "Fixplor",
            "disnans" => "Disnans",
            "widfull" => "Widfull",
            "kakiume" => "Kakiume",
            other => other,
        })
        .collect();
    let mut texts = Vec::new();
    if !older.is_empty() {
        texts.push(format!("update needed: {}", older.join(", ")));
    }
    if apps.iter().any(|app| unmoved(app)) {
        texts.push("sign in again and open Kakiume to start its sync".to_owned());
    }
    texts
}

fn counts(parts: &[(&str, u64)]) -> Vec<String> {
    parts
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(what, count)| format!("{count} {what}"))
        .collect()
}

/// `this device → share: 240 deleted`. The app settings go to the server instead.
pub fn confirm(confirm: &Confirm, app_settings: bool) -> String {
    let side = if app_settings { "server" } else { "share" };
    let source = match confirm.source.as_str() {
        "this" => format!("this device → {side}"),
        "server" => format!("{side} → this device"),
        _ => side.to_owned(),
    };
    let counts = counts(&[
        ("deleted", confirm.deleted),
        ("changed", confirm.changed),
        ("added", confirm.added),
    ]);
    format!("{source}: {}", counts.join(", "))
}

/// The first line of a folder, and where it is.
pub fn folder(folder: &Folder) -> Vec<String> {
    let mut parts = vec![state(&folder.state, folder.app_settings).to_owned()];
    if folder.conflicts > 0 {
        parts.push(plural(folder.conflicts, "conflict"));
    }
    if let Some(waiting) = &folder.confirm {
        parts.extend(counts(&[
            ("deleted", waiting.deleted),
            ("changed", waiting.changed),
            ("added", waiting.added),
        ]));
    }
    if folder.problems > 0 {
        parts.push(format!("cannot sync {}", plural(folder.problems, "file")));
    }
    parts.extend(outdated(&folder.outdated));
    parts.push(match folder.last_synced_ms {
        Some(ms) => format!("last sync {}", time(ms)),
        None => "not synced yet".to_owned(),
    });
    // The app settings are named as they are typed
    let (name, place) = if folder.app_settings {
        (
            "app-settings".to_owned(),
            format!("  {}", shown(&folder.root)),
        )
    } else {
        (
            shown(&folder.name),
            format!("  {} → public/{}", shown(&folder.root), shown(&folder.path)),
        )
    };
    vec![format!("{name}: {}", parts.join(", ")), place]
}

/// A folder of the server which this device does not have.
pub fn remote_folder(folder: &ServerFolder) -> Vec<String> {
    vec![
        format!("{}: not on this device", shown(&folder.name)),
        format!("  public/{}", shown(&folder.path)),
    ]
}

/// How another device's folder stands.
pub fn device(device: &Device, me: &str) -> String {
    let state = match device.status {
        DeviceStatus::Latest => "up to date".to_owned(),
        DeviceStatus::Syncing => "syncing".to_owned(),
        DeviceStatus::Paused => "paused".to_owned(),
        _ if device.pending > 0 => format!("{} pending", device.pending),
        _ => "not checked".to_owned(),
    };
    let this = if device.id == me {
        " (this device)"
    } else {
        ""
    };
    let synced = match device.synced_ms {
        Some(ms) if device.status != DeviceStatus::Latest => format!(", last sync {}", time(ms)),
        _ => String::new(),
    };
    format!("{}{this}: {state}{synced}", shown(&device.name))
}

/// Who made a content: a device, or a write to the share.
pub fn who(who: &Who) -> String {
    if who.device.is_empty() {
        "share".to_owned()
    } else {
        shown(&who.device)
    }
}

/// What an entry of the history is listed as.
pub fn entry_title(entry: &Entry) -> String {
    let path = shown(&entry.path);
    match (entry.target_ms, entry.kind) {
        (Some(ms), ChangeKind::Undo) => format!("undo of {}", time(ms)),
        (Some(ms), ChangeKind::Point) => format!("restored to {}", time(ms)),
        (_, ChangeKind::File | ChangeKind::Version) => format!("restored {path}"),
        (_, ChangeKind::Resolve) => format!("resolved the conflict of {path}"),
        _ if entry.files > 1 => format!("{path} and {} more", entry.files - 1),
        _ => path,
    }
}

pub fn entry_counts(changes: &ChangeCounts) -> String {
    counts(&[
        ("added", changes.added),
        ("changed", changes.changed),
        ("deleted", changes.deleted),
        ("moved", changes.moved),
    ])
    .join(", ")
}

pub fn action(action: FileAction) -> &'static str {
    match action {
        FileAction::Added => "added",
        FileAction::Deleted => "deleted",
        FileAction::Moved => "moved",
        FileAction::Changed | FileAction::Unknown => "changed",
    }
}

pub fn problem(kind: &str) -> &'static str {
    match kind {
        "invalid_name" => "the name cannot be used",
        "name_clash" => "another name differs only in letter case",
        "link" => "a link",
        "special" => "not a regular file",
        "other_file_system" => "on another drive",
        "unreadable" => "cannot be read",
        "blocked" => "cannot be written",
        "bad_server_entry" => "invalid data from the server",
        "rejected" => "rejected by the server",
        "server_no_space" => "no space on the server",
        "server_permission" => "cannot be written on the server",
        "server_failed" => "failed on the server",
        "failed" => "reading or writing failed",
        _ => "cannot sync",
    }
}

/// The lines of two texts: `-` only in `before`, `+` only in `after`.
pub fn diff(before: &str, after: &str) -> Vec<String> {
    let before = before.replace("\r\n", "\n");
    let after = after.replace("\r\n", "\n");
    let diff = TextDiff::from_lines(&before, &after);
    let mut lines = Vec::new();
    for change in diff.iter_all_changes() {
        let sign = match change.tag() {
            ChangeTag::Delete => '-',
            ChangeTag::Insert => '+',
            ChangeTag::Equal => ' ',
        };
        let line = change.to_string_lossy();
        let line = line.strip_suffix('\n').unwrap_or(&line);
        lines.push(format!("{sign}{}", shown(line)));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_those_of_the_screen() {
        for (bytes, text) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KB"),
            (10 * 1024, "10 KB"),
            (3_565_000, "3.4 MB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn a_difference_marks_the_lines_of_each_side() {
        assert_eq!(
            diff("a\r\nb\nc\n", "a\nB\u{1b}\nc\n"),
            [" a", "-b", "+B\\u{1B}", " c"]
        );
    }
}
