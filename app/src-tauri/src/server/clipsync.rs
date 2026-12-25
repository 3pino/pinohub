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

/// What has been seen on the clipboard.
#[derive(Default)]
pub struct Seen {
    /// Whether the clipboard has been looked at (or pinohub has put a text there) since pinohub started.
    looked: bool,
    /// The last text seen on the clipboard or put there by pinohub.
    last: Option<String>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen {
    looked: false,
    last: None,
});

/// What to do with what the clipboard holds now; `Some`: send it. The text becomes the last one seen either way, so a
/// text copied while the server was away is not sent later.
pub fn changed(seen: &mut Seen, now: Option<String>) -> Option<String> {
    // The first look (pinohub started): what is there is not a new copy. It counts even when there is no text to
    // read (the clipboard is empty, or holds an image), or the first text copied after that would count as the one
    // that was there before, and never be sent.
    let first = !seen.looked;
    seen.looked = true;
    let now = now?;
    if seen.last.as_deref() == Some(now.as_str()) {
        return None;
    }
    seen.last = Some(now.clone());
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
            let send = match SEEN.lock() {
                Ok(mut seen) => changed(&mut seen, now),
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
                crate::diag::warn_change("clip", &format!("cannot send the copied text: {e}"));
            }
        }
    });
}

/// Puts a text from another of the user's devices on the clipboard (and remembers it, not to send it back).
pub fn put(app: &AppHandle, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    if let Ok(mut seen) = SEEN.lock() {
        seen.looked = true;
        seen.last = Some(text.clone());
    }
    app.clipboard()
        .write_text(text)
        .map_err(|e| format!("クリップボードに書けません（{e}）"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(last: &str) -> Seen {
        Seen {
            looked: true,
            last: Some(last.into()),
        }
    }

    #[test]
    fn what_was_there_at_start_is_not_sent() {
        let mut s = Seen::default();
        assert_eq!(changed(&mut s, Some("old".into())), None);
        assert_eq!(changed(&mut s, Some("new".into())), Some("new".into()));
    }

    #[test]
    fn the_first_copy_after_an_empty_start_is_sent() {
        // The clipboard had no text when pinohub started (just after login, or an image): that first look is over,
        // so the first text copied afterwards is a new copy
        let mut s = Seen::default();
        assert_eq!(changed(&mut s, None), None);
        assert_eq!(changed(&mut s, Some("first".into())), Some("first".into()));
    }

    #[test]
    fn the_same_text_is_sent_once() {
        let mut s = seen("a");
        assert_eq!(changed(&mut s, Some("b".into())), Some("b".into()));
        assert_eq!(changed(&mut s, Some("b".into())), None);
    }

    #[test]
    fn a_text_put_by_pinohub_is_not_sent_back() {
        // put() remembers the text it writes; the next read sees the same text (even if it is the first look)
        let mut s = seen("from the phone");
        assert_eq!(changed(&mut s, Some("from the phone".into())), None);
    }

    #[test]
    fn empty_unreadable_and_huge_texts_are_not_sent() {
        let mut s = seen("a");
        assert_eq!(changed(&mut s, None), None);
        assert_eq!(s.last.as_deref(), Some("a"));
        assert_eq!(changed(&mut s, Some("  ".into())), None);
        assert_eq!(changed(&mut s, Some("x".repeat(MAX_TEXT + 1))), None);
        assert_eq!(changed(&mut s, Some("b".into())), Some("b".into()));
    }
}
