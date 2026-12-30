//! The words of the screen (app/src/lib/sync.ts), for lines of a terminal.

use pinohub_sync_ipc::protocol::{ChangeCounts, ChangeKind, Device, DeviceStatus, FileAction};
use similar::{ChangeTag, TextDiff};

use super::model::{Confirm, Entry, Folder, ServerFolder, Who};
use crate::output;

/// A value of another device or of the server in a line: nothing in it may move the cursor or start a line.
pub fn shown(value: &str) -> String {
    output::escape_human_multiline(value).replace('\n', "\\n")
}

pub fn time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| "不明".to_owned(),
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
    format!("{count} 件　{}", size(bytes))
}

pub fn state(state: &str, app_settings: bool) -> &str {
    match state {
        "up_to_date" => "最新",
        "syncing" => "同期中",
        "paused" => "一時停止中",
        "pausing" => "停止処理中",
        "reverting" => "元に戻す処理中",
        "confirm" => "確認が必要",
        "offline" => "接続できません",
        "no_server" => "サーバー未設定",
        "local_missing" => "このデバイスのフォルダが見つかりません",
        // 「アプリの設定」 is in no folder of the share
        "remote_missing" if app_settings => "サーバーのフォルダが見つかりません",
        "remote_missing" => "共有のフォルダが見つかりません",
        "server_changed" => "サーバーが変更されました",
        "disk_full" => "空き容量不足",
        "update_required" => "更新が必要",
        "unsupported" => "サーバーが未対応",
        "failed" => "同期エラー",
        "removing" => "解除中",
        other => other,
    }
}

/// What the server answered about its folders, unless it gave them.
pub fn server_state(state: &str) -> Option<&str> {
    match state {
        "ok" => None,
        "unset" => Some("サーバー未設定"),
        "unsupported" => Some("サーバーが未対応です"),
        "update_required" => Some("更新が必要です"),
        "offline" => Some("接続できません"),
        other => Some(other),
    }
}

pub fn policy(policy: Option<&str>) -> &str {
    match policy {
        Some("latest") => "最新を採用",
        Some(_) => "手動で選択",
        None => "不明",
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
        texts.push(format!("{} の更新が必要", older.join("・")));
    }
    if apps.iter().any(|app| unmoved(app)) {
        texts.push("サインインし直して Kakiume を開くと同期開始".to_owned());
    }
    texts
}

fn counts(parts: &[(&str, u64)]) -> Vec<String> {
    parts
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(what, count)| format!("{what} {count} 件"))
        .collect()
}

/// 「このデバイス → 共有　削除 240 件」. 「アプリの設定」 goes to the server instead.
pub fn confirm(confirm: &Confirm, app_settings: bool) -> String {
    let source = match confirm.source.as_str() {
        "this" => "このデバイス → 共有",
        "server" => "共有 → このデバイス",
        _ => "共有",
    };
    let source = if app_settings {
        source.replace("共有", "サーバー")
    } else {
        source.to_owned()
    };
    let counts = counts(&[
        ("削除", confirm.deleted),
        ("変更", confirm.changed),
        ("追加", confirm.added),
    ]);
    format!("{source}　{}", counts.join("・"))
}

/// The first line of a folder, and where it is.
pub fn folder(folder: &Folder) -> Vec<String> {
    let mut parts = vec![state(&folder.state, folder.app_settings).to_owned()];
    if folder.conflicts > 0 {
        parts.push(format!("競合 {} 件", folder.conflicts));
    }
    if let Some(waiting) = &folder.confirm {
        parts.extend(counts(&[
            ("削除", waiting.deleted),
            ("変更", waiting.changed),
            ("追加", waiting.added),
        ]));
    }
    if folder.problems > 0 {
        parts.push(format!("同期できないファイル {} 件", folder.problems));
    }
    parts.extend(outdated(&folder.outdated));
    parts.push(match folder.last_synced_ms {
        Some(ms) => format!("最終同期 {}", time(ms)),
        None => "未同期".to_owned(),
    });
    let place = if folder.app_settings {
        format!("  {}", shown(&folder.root))
    } else {
        format!("  {} → public/{}", shown(&folder.root), shown(&folder.path))
    };
    vec![
        format!("{}: {}", shown(&folder.name), parts.join("、")),
        place,
    ]
}

/// A folder of the server which this device does not have.
pub fn remote_folder(folder: &ServerFolder) -> Vec<String> {
    vec![
        format!("{}: このデバイスに未追加", shown(&folder.name)),
        format!("  public/{}", shown(&folder.path)),
    ]
}

/// How another device's folder stands.
pub fn device(device: &Device, me: &str) -> String {
    let state = match device.status {
        DeviceStatus::Latest => "最新".to_owned(),
        DeviceStatus::Syncing => "同期中".to_owned(),
        DeviceStatus::Paused => "一時停止中".to_owned(),
        _ if device.pending > 0 => format!("未反映 {} 件", device.pending),
        _ => "未確認".to_owned(),
    };
    let this = if device.id == me {
        "（このデバイス）"
    } else {
        ""
    };
    let synced = match device.synced_ms {
        Some(ms) if device.status != DeviceStatus::Latest => format!("、最終同期 {}", time(ms)),
        _ => String::new(),
    };
    format!("{}{this}: {state}{synced}", shown(&device.name))
}

/// Who made a content; `share`: how a write to the share is named.
pub fn who(who: &Who, share: &str) -> String {
    if who.device.is_empty() {
        share.to_owned()
    } else {
        shown(&who.device)
    }
}

/// What an entry of the history is listed as.
pub fn entry_title(entry: &Entry) -> String {
    let path = shown(&entry.path);
    match (entry.target_ms, entry.kind) {
        (Some(ms), ChangeKind::Undo) => format!("{} の取り消し", time(ms)),
        (Some(ms), ChangeKind::Point) => format!("{} の時点を復元", time(ms)),
        (_, ChangeKind::File | ChangeKind::Version) => format!("{path} の復元"),
        (_, ChangeKind::Resolve) => format!("{path} の競合の解決"),
        _ if entry.files > 1 => format!("{path} 他 {} 件", entry.files - 1),
        _ => path,
    }
}

pub fn entry_counts(changes: &ChangeCounts) -> String {
    counts(&[
        ("追加", changes.added),
        ("変更", changes.changed),
        ("削除", changes.deleted),
        ("移動", changes.moved),
    ])
    .join("・")
}

pub fn action(action: FileAction) -> &'static str {
    match action {
        FileAction::Added => "追加",
        FileAction::Deleted => "削除",
        FileAction::Moved => "移動",
        FileAction::Changed | FileAction::Unknown => "変更",
    }
}

pub fn problem(kind: &str) -> &'static str {
    match kind {
        "invalid_name" => "使えない名前",
        "name_clash" => "大文字と小文字のみ違う名前",
        "link" => "リンク",
        "special" => "通常のファイルではありません",
        "other_file_system" => "別のドライブ",
        "unreadable" => "読み取れません",
        "blocked" => "書き込めません",
        "bad_server_entry" => "サーバーの内容が不正",
        "rejected" => "サーバーが拒否",
        "server_no_space" => "サーバーの空き容量不足",
        "server_permission" => "サーバーで書き込めません",
        "server_failed" => "サーバーで失敗",
        "failed" => "読み書きに失敗",
        _ => "同期できません",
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
