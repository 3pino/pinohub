//! The clipboard kept in step across the user's own devices (Pinohub Clip, development/push.md): a text copied on
//! this PC goes into the history and to the user's other devices, and a text one of them sent is put on
//! this PC's clipboard (without a notification). Only texts; a phone does not send what is copied on it.
//!
//! The clipboard is read once a second. What pinohub itself put there (a text that came from another
//! device) is remembered, so that it is not sent back.

use super::protocol;
use super::ServerLink;
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;

const EVERY: Duration = Duration::from_secs(1);
/// Bigger texts are not sent by themselves (a copied log, a whole file): the Clip screen can still send them.
pub const MAX_TEXT: usize = 1024 * 1024;

/// The last text seen on the clipboard or put there by pinohub.
static LAST: Mutex<Option<String>> = Mutex::new(None);

/// What to do with what the clipboard holds now; `Some`: send it. `last` becomes `now` either way, so a
/// text copied while the server was away is not sent later.
pub fn changed(last: &mut Option<String>, now: Option<String>) -> Option<String> {
    let now = now?;
    if last.as_deref() == Some(now.as_str()) {
        return None;
    }
    // The first read (pinohub started): what was there before is not a new copy
    let first = last.is_none();
    *last = Some(now.clone());
    if first || now.trim().is_empty() || now.len() > MAX_TEXT {
        return None;
    }
    Some(now)
}

fn read(app: &AppHandle) -> Option<String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().read_text().ok()
}

/// Watches the clipboard while pinohub runs.
pub fn start(app: &AppHandle, link: ServerLink) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            let a = app.clone();
            let now = tauri::async_runtime::spawn_blocking(move || read(&a))
                .await
                .ok()
                .flatten();
            let send = match LAST.lock() {
                Ok(mut last) => changed(&mut last, now),
                Err(_) => None,
            };
            let Some(text) = send else { continue };
            if link.status().state != "connected" {
                continue;
            }
            // To the user's own devices only (`to` empty)
            let query = protocol::create_query("text", &[], "", "text/plain", link.device());
            let size = text.len() as u64;
            if let Err(e) = link
                .send_clip(query, "text/plain; charset=utf-8", text.into(), size)
                .await
            {
                eprintln!("pinohub: cannot send the copied text: {e}");
            }
        }
    });
}

/// Puts a text from another of the user's devices on the clipboard (and remembers it, not to send it back).
pub fn put(app: &AppHandle, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    if let Ok(mut last) = LAST.lock() {
        *last = Some(text.clone());
    }
    app.clipboard()
        .write_text(text)
        .map_err(|e| format!("クリップボードに書けません（{e}）"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_there_at_start_is_not_sent() {
        let mut last = None;
        assert_eq!(changed(&mut last, Some("old".into())), None);
        assert_eq!(changed(&mut last, Some("new".into())), Some("new".into()));
    }

    #[test]
    fn the_same_text_is_sent_once() {
        let mut last = Some("a".into());
        assert_eq!(changed(&mut last, Some("b".into())), Some("b".into()));
        assert_eq!(changed(&mut last, Some("b".into())), None);
    }

    #[test]
    fn a_text_put_by_pinohub_is_not_sent_back() {
        // put() sets LAST to the text it writes; the next read sees the same text
        let mut last = Some("from the phone".into());
        assert_eq!(changed(&mut last, Some("from the phone".into())), None);
    }

    #[test]
    fn empty_unreadable_and_huge_texts_are_not_sent() {
        let mut last = Some("a".into());
        assert_eq!(changed(&mut last, None), None);
        assert_eq!(last.as_deref(), Some("a"));
        assert_eq!(changed(&mut last, Some("  ".into())), None);
        assert_eq!(changed(&mut last, Some("x".repeat(MAX_TEXT + 1))), None);
        assert_eq!(changed(&mut last, Some("b".into())), Some("b".into()));
    }
}
