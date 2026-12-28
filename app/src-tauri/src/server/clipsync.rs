//! The clipboard kept in step across the user's own devices (Pinohub Clip, development/push.md): a text or a picture
//! copied on this PC goes into the history and to the user's other devices, whatever its size, and a text one of them
//! sent is put on this PC's clipboard (without a notification). What the app that copied marks as not to be kept is not
//! sent. A phone does the same in its own way (copy/).
//!
//! What pinohub itself puts on the clipboard (a text from another device, a copy from the history) is remembered, so
//! that it is not sent again.

use super::clipboard::{self, Copied};
use super::protocol;
use super::ServerLink;
use sha2::{Digest, Sha256};
use std::sync::{Mutex, MutexGuard};
use tauri::image::Image;
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

/// What tells one content from another: an app may set the clipboard several times for one copy.
type Mark = [u8; 32];

/// The content last seen on the clipboard or put there by pinohub.
static LAST: Mutex<Option<Mark>> = Mutex::new(None);

fn last() -> MutexGuard<'static, Option<Mark>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

fn mark(kind: &str, parts: &[&[u8]]) -> Mark {
    let mut hash = Sha256::new();
    hash.update(kind.as_bytes());
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn text_mark(text: &str) -> Mark {
    mark("text", &[text.as_bytes()])
}

/// By its pixels, not by its file: the same picture comes back from the clipboard as another file.
fn pixels_mark(width: u32, height: u32, rgba: &[u8]) -> Mark {
    mark("pixels", &[&width.to_le_bytes(), &height.to_le_bytes(), rgba])
}

/// None: nothing which is sent.
fn mark_of(copied: &Copied) -> Option<Mark> {
    match copied {
        Copied::Text(text) => Some(text_mark(text)),
        Copied::Picture(picture) => Some(match clipboard::pixels(&picture.bytes) {
            Some((width, height, rgba)) => pixels_mark(width, height, &rgba),
            None => mark("file", &[&picture.bytes]),
        }),
        Copied::Private | Copied::Other => None,
    }
}

/// Whether what was copied is to be sent. It becomes the last one seen either way, so that what was copied while the
/// server was away is not sent later. `existing`: it was there when pinohub started looking, so it is not a new copy.
fn changed(last: &mut Option<Mark>, now: Option<Mark>, existing: bool) -> bool {
    let Some(now) = now else { return false };
    if *last == Some(now) {
        return false;
    }
    *last = Some(now);
    !existing
}

/// Watches the clipboard while pinohub runs.
pub fn start(link: ServerLink) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Copied>();
    let server = link.clone();
    clipboard::watch(move |copied, existing| {
        let now = mark_of(&copied);
        if changed(&mut last(), now, existing) && server.status().state == "connected" {
            let _ = tx.send(copied);
        }
    });
    // One after another, in the order they were copied
    tauri::async_runtime::spawn(async move {
        while let Some(copied) = rx.recv().await {
            if let Err(e) = send(&link, copied).await {
                crate::diag::warn_change("clip", &format!("cannot send what was copied: {e}"));
            }
        }
    });
}

async fn send(link: &ServerLink, copied: Copied) -> Result<(), String> {
    let (kind, name, mime, content_type, body) = match copied {
        Copied::Text(text) => (
            "text",
            String::new(),
            "text/plain",
            "text/plain; charset=utf-8",
            text.into_bytes(),
        ),
        Copied::Picture(p) => ("image", p.name(), p.mime, p.mime, p.bytes),
        Copied::Private | Copied::Other => return Ok(()),
    };
    // To the user's own devices only (`to` empty)
    let query = protocol::create_query(kind, &[], &name, mime, link.device());
    let size = body.len() as u64;
    link.send_clip(query, content_type, body.into(), size)
        .await
        .map(|_| ())
}

/// Puts a text on the clipboard (from another of the user's devices, or from the history); it is not sent again.
pub fn put(app: &AppHandle, text: String) -> Result<(), String> {
    *last() = Some(text_mark(&text));
    app.clipboard().write_text(text).map_err(cannot_write)
}

/// The same for a picture of the history.
pub fn put_image(app: &AppHandle, image: &Image<'_>) -> Result<(), String> {
    *last() = Some(pixels_mark(image.width(), image.height(), image.rgba()));
    app.clipboard().write_image(image).map_err(cannot_write)
}

fn cannot_write(e: tauri_plugin_clipboard_manager::Error) -> String {
    format!("クリップボードに書けません（{e}）")
}

#[cfg(test)]
mod tests {
    use super::clipboard::Picture;
    use super::*;

    /// Whether the watch sends what it sees.
    fn sent(last: &mut Option<Mark>, copied: Copied) -> bool {
        let now = mark_of(&copied);
        changed(last, now, false)
    }

    fn text(t: &str) -> Copied {
        Copied::Text(t.into())
    }

    fn picture(format: image::ImageFormat, shade: u8) -> Copied {
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(2, 2, image::Rgb([shade, 0, 0]))
            .write_to(&mut file, format)
            .unwrap();
        Copied::Picture(Picture {
            mime: "image/png",
            bytes: file.into_inner(),
        })
    }

    #[test]
    fn what_was_there_at_start_is_not_sent() {
        let mut last = None;
        assert!(!changed(&mut last, mark_of(&text("old")), true));
        assert!(!sent(&mut last, text("old")));
        assert!(sent(&mut last, text("new")));
    }

    #[test]
    fn one_content_is_sent_once() {
        let mut last = None;
        let png = picture(image::ImageFormat::Png, 1);
        assert!(sent(&mut last, png.clone()));
        assert!(!sent(&mut last, png.clone()));
        // Told of again as another file of the same pixels
        assert!(!sent(&mut last, picture(image::ImageFormat::Bmp, 1)));
        // One screenshot after another, a text, and the first picture again
        assert!(sent(&mut last, picture(image::ImageFormat::Png, 2)));
        assert!(sent(&mut last, text("a")));
        assert!(sent(&mut last, png));
    }

    #[test]
    fn nothing_and_secrets_are_not_sent_and_any_size_is() {
        let mut last = None;
        assert!(sent(&mut last, text("a")));
        assert!(!sent(&mut last, Copied::Private));
        assert!(!sent(&mut last, Copied::Other));
        assert!(!sent(&mut last, text("a")));
        assert!(sent(&mut last, text(&"x".repeat(3 * 1024 * 1024))));
    }

    #[test]
    fn what_pinohub_put_there_is_not_sent_back() {
        // put() and put_image() mark what they write; the watch then sees the same content
        let mut last = Some(text_mark("from the phone"));
        assert!(!sent(&mut last, text("from the phone")));
        let mut last = Some(pixels_mark(2, 2, &[3, 0, 0, 255].repeat(4)));
        assert!(!sent(&mut last, picture(image::ImageFormat::Png, 3)));
    }
}
