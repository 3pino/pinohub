//! The clipboard kept in step across the user's own devices (Pinohub Clip, development/push.md): a text or a picture
//! copied on this PC goes into the history and to the user's other devices, whatever its size, and a text or a picture
//! one of them sent is put on this PC's clipboard (without a notification). What the app that copied marks as not to be
//! kept is not sent. A phone does the same in its own way (copy/).
//!
//! What pinohub itself puts on the clipboard (from another device, or from the history) is remembered, so that it is
//! not sent again.

use super::clipboard::{self, Copied};
use super::protocol;
use super::ServerLink;
use sha2::{Digest, Sha256};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tauri::image::Image;
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

/// What tells one content from another: an app may set the clipboard several times for one copy.
type Mark = [u8; 32];

struct State {
    /// The content last seen on the clipboard or put there by pinohub.
    last: Option<Mark>,
    /// Grows with every copy on this PC and with every clip from another device which is being read: a clip goes on
    /// the clipboard only while its number is still the latest.
    copies: u64,
}

static STATE: Mutex<State> = Mutex::new(State {
    last: None,
    copies: 0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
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
        Copied::Private | Copied::Empty | Copied::Other => None,
    }
}

/// Notes what the watch saw (`now`: its mark); whether it is to be sent. It becomes the last one seen either way, so
/// that what was copied while the server was away is not sent later. `existing`: it was there when pinohub started
/// looking, so it is not a new copy.
fn note(state: &mut State, copied: &Copied, now: Option<Mark>, existing: bool) -> bool {
    if now.is_some() && state.last == now {
        return false;
    }
    // A new copy (files and a password too, an emptied clipboard not): a clip being read does not replace it
    if !existing && *copied != Copied::Empty {
        state.copies += 1;
    }
    if now.is_none() {
        return false;
    }
    state.last = now;
    !existing
}

/// Watches the clipboard while pinohub runs.
pub fn start(link: ServerLink) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Copied>();
    let server = link.clone();
    clipboard::watch(move |copied, existing| {
        let now = mark_of(&copied);
        let new = note(&mut state(), &copied, now, existing);
        if new && server.status().state == "connected" {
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
        Copied::Private | Copied::Empty | Copied::Other => return Ok(()),
    };
    // To the user's own devices only (`to` empty)
    let query = protocol::create_query(kind, &[], &name, mime, link.device());
    let size = body.len() as u64;
    link.send_clip(query, content_type, body.into(), size)
        .await
        .map(|_| ())
}

/// Puts a text of the history on the clipboard; it is not sent again.
pub fn put(app: &AppHandle, text: String) -> Result<(), String> {
    let mut state = state();
    state.copies += 1;
    write_text(app, &mut state, text)
}

/// The same for a picture of the history.
pub fn put_image(app: &AppHandle, image: &Image<'_>) -> Result<(), String> {
    let mut state = state();
    state.copies += 1;
    write_image(app, &mut state, image)
}

/// What was read of a clip from another device.
pub enum Received {
    Text(String),
    /// The picture's file.
    Picture(Vec<u8>),
}

/// A clip from another device is about to be read: the number to [`put_received`] it with.
pub fn expect() -> u64 {
    let mut state = state();
    state.copies += 1;
    state.copies
}

/// Puts a clip from another device on the clipboard, unless something was copied or a later clip came since
/// [`expect`] gave `number`; it is not sent again.
pub fn put_received(app: &AppHandle, number: u64, received: Received) -> Result<(), String> {
    match received {
        Received::Text(text) => if_latest(number, |state| write_text(app, state, text)),
        Received::Picture(file) => {
            let (width, height, rgba) =
                clipboard::pixels(&file).ok_or("the picture cannot be read")?;
            let image = Image::new_owned(rgba, width, height);
            if_latest(number, |state| write_image(app, state, &image))
        }
    }
}

fn if_latest(
    number: u64,
    put: impl FnOnce(&mut State) -> Result<(), String>,
) -> Result<(), String> {
    // A copy the watch is still reading is counted first
    while clipboard::unread() {
        std::thread::sleep(Duration::from_millis(50));
    }
    // Held while writing, so that a later clip is not written before this one
    let mut state = state();
    if state.copies != number {
        return Ok(());
    }
    put(&mut state)
}

fn write_text(app: &AppHandle, state: &mut State, text: String) -> Result<(), String> {
    state.last = Some(text_mark(&text));
    app.clipboard().write_text(text).map_err(cannot_write)
}

fn write_image(app: &AppHandle, state: &mut State, image: &Image<'_>) -> Result<(), String> {
    state.last = Some(pixels_mark(image.width(), image.height(), image.rgba()));
    app.clipboard().write_image(image).map_err(cannot_write)
}

fn cannot_write(e: tauri_plugin_clipboard_manager::Error) -> String {
    format!("クリップボードに書けません（{e}）")
}

#[cfg(test)]
mod tests {
    use super::clipboard::Picture;
    use super::*;

    fn fresh(last: Option<Mark>) -> State {
        State { last, copies: 0 }
    }

    /// Whether the watch sends what it sees.
    fn sent(state: &mut State, copied: Copied) -> bool {
        let now = mark_of(&copied);
        note(state, &copied, now, false)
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
        let mut last = fresh(None);
        let old = text("old");
        assert!(!note(&mut last, &old, mark_of(&old), true));
        assert!(!sent(&mut last, text("old")));
        assert!(sent(&mut last, text("new")));
    }

    #[test]
    fn one_content_is_sent_once() {
        let mut last = fresh(None);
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
        let mut last = fresh(None);
        assert!(sent(&mut last, text("a")));
        assert!(!sent(&mut last, Copied::Private));
        assert!(!sent(&mut last, Copied::Other));
        assert!(!sent(&mut last, text("a")));
        assert!(sent(&mut last, text(&"x".repeat(3 * 1024 * 1024))));
    }

    #[test]
    fn what_pinohub_put_there_is_not_sent_back() {
        // Each write marks what it writes; the watch then sees the same content, which is no copy of the user's
        let mut last = fresh(Some(text_mark("from the phone")));
        assert!(!sent(&mut last, text("from the phone")));
        assert_eq!(last.copies, 0);
        let mut last = fresh(Some(pixels_mark(2, 2, &[3, 0, 0, 255].repeat(4))));
        assert!(!sent(&mut last, picture(image::ImageFormat::Png, 3)));
        assert_eq!(last.copies, 0);
    }

    #[test]
    fn a_copy_of_any_kind_is_counted_and_an_emptied_clipboard_is_not() {
        let mut state = fresh(None);
        for copied in [
            text("a"),
            picture(image::ImageFormat::Png, 1),
            Copied::Private,
            Copied::Other,
        ] {
            let before = state.copies;
            sent(&mut state, copied.clone());
            assert_eq!(state.copies, before + 1, "{copied:?}");
        }
        sent(&mut state, Copied::Empty);
        assert_eq!(state.copies, 4);
    }

    /// The one test of the clips from other devices: it counts in the state of the whole process.
    #[test]
    fn the_last_clip_stays_and_so_does_a_later_copy() {
        let put = |number| {
            let mut written = false;
            if_latest(number, |_| {
                written = true;
                Ok(())
            })
            .unwrap();
            written
        };
        // Two pictures one after another, the first read after the second
        let (first, second) = (expect(), expect());
        assert!(put(second));
        assert!(!put(first));
        // The user copies something while one is read
        let third = expect();
        sent(&mut state(), text("mine"));
        assert!(!put(third));
    }
}
