//! `dev pinohub sync`: the status of Pinohub Sync, which the app writes to `<data>/local/sync/status.json`
//! (app/src-tauri/src/sync). `local/` is under `app/` once it has moved there.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use app_paths::{AppPaths, WorksHome};
use serde_json::{json, Value};

pub fn status_file() -> Option<PathBuf> {
    // As the app finds its folder
    let data = match std::env::var_os("PINOHUB_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => WorksHome::resolve()
            .ok()?
            .app("pinohub")
            .ok()?
            .root()
            .to_path_buf(),
    };
    let local = AppPaths::from_root(&data).map_or_else(|_| data.join("local"), |app| app.local_dir());
    Some(local.join("sync").join("status.json"))
}

/// No file: there has never been a sync folder.
pub fn read(file: Option<&Path>) -> io::Result<Value> {
    let none = || json!({ "attention": 0, "folders": [] });
    let Some(file) = file else {
        return Ok(none());
    };
    match fs::read(file) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(none()),
        Err(e) => Err(e),
    }
}

fn state_text(state: &str) -> &str {
    match state {
        "up_to_date" => "最新",
        "syncing" => "同期中",
        "paused" => "一時停止中",
        "pausing" => "停止処理中",
        "reverting" => "元に戻す処理中",
        "keeping" => "このデバイスの内容を反映中",
        "confirm" => "確認が必要",
        "offline" => "接続できません",
        "no_server" => "サーバー未設定",
        "local_missing" => "このデバイスのフォルダが見つかりません",
        "remote_missing" => "共有のフォルダが見つかりません",
        "server_changed" => "サーバーが変更されました",
        "disk_full" => "空き容量不足",
        "update_required" => "更新が必要",
        "unsupported" => "サーバーが未対応",
        "failed" => "エラー",
        "removing" => "解除中",
        other => other,
    }
}

fn time_text(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| "不明".to_owned(),
        |at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

/// The lines for a person.
pub fn lines(status: &Value) -> Vec<String> {
    if status["unreadable"].as_bool() == Some(true) {
        return vec!["同期の設定を読み込めません".to_owned()];
    }
    let folders = status["folders"].as_array().map_or(&[][..], Vec::as_slice);
    if folders.is_empty() {
        return vec!["同期フォルダはありません".to_owned()];
    }
    let mut lines = Vec::new();
    for folder in folders {
        let text = |key: &str| folder[key].as_str().unwrap_or_default();
        let number = |value: &Value| value.as_u64().unwrap_or(0);
        // 「アプリの設定」 is in no folder of the share
        let app_settings = folder["appSettings"].as_bool() == Some(true);
        let mut parts = vec![match state_text(text("state")) {
            "共有のフォルダが見つかりません" if app_settings => {
                "サーバーのフォルダが見つかりません"
            }
            state => state,
        }
        .to_owned()];
        if number(&folder["conflicts"]) > 0 {
            parts.push(format!("競合 {} 件", number(&folder["conflicts"])));
        }
        if folder["confirm"].is_object() {
            for (key, what) in [("deleted", "削除"), ("changed", "変更")] {
                let count = number(&folder["confirm"][key]);
                if count > 0 {
                    parts.push(format!("{what} {count} 件"));
                }
            }
        }
        if number(&folder["problems"]) > 0 {
            parts.push(format!(
                "同期できないファイル {} 件",
                number(&folder["problems"])
            ));
        }
        parts.push(match folder["lastSyncedMs"].as_i64() {
            Some(ms) => format!("最終同期 {}", time_text(ms)),
            None => "未同期".to_owned(),
        });
        lines.push(format!("{}: {}", text("name"), parts.join("、")));
        lines.push(if app_settings {
            format!("  {}", text("root"))
        } else {
            format!("  {} → public/{}", text("root"), text("path"))
        });
    }
    lines
}
