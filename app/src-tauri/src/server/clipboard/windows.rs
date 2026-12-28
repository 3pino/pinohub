//! Windows: the clipboard's sequence number is looked at (it grows with every change, and costs no opening of the
//! clipboard), and the content is read when it changed.

use super::{png_of, Copied, Picture};
use clipboard_win::{formats, raw, register_format, Clipboard};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const EVERY: Duration = Duration::from_millis(500);
/// How often one change is tried before it is left: an app may hold the clipboard open, or render late.
const TRIES: u32 = 20;

/// The clipboard's number at the last read (0: not read yet).
static READ: AtomicU32 = AtomicU32::new(0);

pub fn unread() -> bool {
    let read = READ.load(Ordering::SeqCst);
    read != 0 && raw::seq_num().is_some_and(|n| n.get() != read)
}

pub fn run(mut seen: impl FnMut(Copied, bool)) {
    let number = || raw::seq_num().map(|n| n.get());
    // The number at the last read; the first one is of what was there when pinohub started
    let mut last = None;
    let mut first = true;
    let mut failed = 0;
    loop {
        let now = number();
        if first || now != last {
            match read() {
                Ok((copied, at)) => {
                    seen(copied, first);
                    READ.store(at.unwrap_or(0), Ordering::SeqCst);
                    (last, first, failed) = (at, false, 0);
                }
                Err(why) => {
                    failed += 1;
                    if failed >= TRIES {
                        crate::diag::warn_change("clip", &format!("cannot read the clipboard: {why}"));
                        READ.store(now.unwrap_or(0), Ordering::SeqCst);
                        (last, first, failed) = (now, false, 0);
                    }
                }
            }
        }
        std::thread::sleep(EVERY);
    }
}

/// What the clipboard holds, and its number (taken while it is open: what an app renders only when asked adds to it).
fn read() -> Result<(Copied, Option<u32>), String> {
    let _open = Clipboard::new_attempts(10).map_err(|e| format!("cannot open it: {e}"))?;
    let copied = content()?;
    Ok((copied, raw::seq_num().map(|n| n.get())))
}

/// The number of a named format, when the clipboard holds it.
fn held(name: &str) -> Option<u32> {
    register_format(name)
        .map(|f| f.get())
        .filter(|&f| raw::is_format_avail(f))
}

fn bytes(format: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    raw::get_vec(format, &mut out).map_err(|e| format!("cannot read format {format}: {e}"))?;
    Ok(out)
}

fn content() -> Result<Copied, String> {
    if private()? {
        return Ok(Copied::Private);
    }
    if raw::is_format_avail(formats::CF_UNICODETEXT) {
        let mut text = Vec::new();
        raw::get_string(&mut text).map_err(|e| format!("cannot read the text: {e}"))?;
        let text = String::from_utf8_lossy(&text).into_owned();
        if !text.trim().is_empty() {
            return Ok(Copied::Text(text));
        }
    }
    // The Snipping Tool, the browsers and most screenshot tools put a PNG file there as it is
    for name in ["PNG", "image/png"] {
        if let Some(format) = held(name) {
            return Ok(Copied::Picture(Picture {
                mime: "image/png",
                bytes: png_only(bytes(format)?),
            }));
        }
    }
    // A bitmap (the Print Screen key, older tools). Windows makes one from a device-independent bitmap too.
    if raw::is_format_avail(formats::CF_BITMAP) {
        let mut bitmap = Vec::new();
        raw::get_bitmap(&mut bitmap).map_err(|e| format!("cannot read the bitmap: {e}"))?;
        return Ok(Copied::Picture(png_of(&bitmap)?));
    }
    if raw::count_formats() == Some(0) {
        return Ok(Copied::Empty);
    }
    Ok(Copied::Other)
}

/// Marked as not to be kept in a history or not to leave the PC, as Windows' own clipboard history and cloud clipboard
/// read it, plus the older mark of clipboard viewers. Password managers set them.
fn private() -> Result<bool, String> {
    if held("ExcludeClipboardContentFromMonitorProcessing").is_some()
        || held("Clipboard Viewer Ignore").is_some()
    {
        return Ok(true);
    }
    for name in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
        if let Some(format) = held(name) {
            // A DWORD; 0: no
            if bytes(format)?.iter().take(4).all(|&b| b == 0) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The PNG file in `block`, without what a memory block has after it.
fn png_only(mut block: Vec<u8>) -> Vec<u8> {
    let mut at = 8;
    while let Some(head) = block.get(at..at + 8) {
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(end) = at.checked_add(12).and_then(|n| n.checked_add(length)) else {
            break;
        };
        if &head[4..] == b"IEND" && end <= block.len() {
            block.truncate(end);
            break;
        }
        at = end;
    }
    block
}

/// The real clipboard of the machine the tests run on: one test at a time.
#[cfg(test)]
mod tests {
    use super::*;
    use clipboard_win::options::NoClear;
    use std::sync::Mutex;

    static ONE: Mutex<()> = Mutex::new(());

    fn png() -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(5, 4, |x, y| image::Rgb([x as u8 * 40, y as u8 * 60, 9]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        png.into_inner()
    }

    fn bmp() -> Vec<u8> {
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::load_from_memory(&png())
            .unwrap()
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        bmp.into_inner()
    }

    /// Empties the clipboard, puts `set` there, and reads it as the watch does.
    fn after(set: impl FnOnce()) -> Copied {
        {
            let _open = Clipboard::new_attempts(100).unwrap();
            raw::empty().unwrap();
            set();
        }
        read().unwrap().0
    }

    fn put(name: &str, data: &[u8]) {
        raw::set_without_clear(register_format(name).unwrap().get(), data).unwrap();
    }

    #[test]
    fn a_picture_in_any_of_its_formats() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // A bitmap only, as the Print Screen key leaves it
        let Copied::Picture(p) = after(|| raw::set_bitmap(&bmp()).unwrap()) else {
            panic!("no picture")
        };
        assert_eq!(p.mime, "image/png");
        assert_eq!(super::super::pixels(&p.bytes), super::super::pixels(&png()));
        // A PNG beside the bitmap, as the Snipping Tool leaves it: the file as it is
        let copied = after(|| {
            raw::set_bitmap(&bmp()).unwrap();
            put("PNG", &png());
        });
        assert_eq!(
            copied,
            Copied::Picture(Picture {
                mime: "image/png",
                bytes: png()
            })
        );
    }

    #[test]
    fn a_text_goes_before_a_picture() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let both = after(|| {
            raw::set_string_with("あい", NoClear).unwrap();
            put("PNG", &png());
        });
        assert_eq!(both, Copied::Text("あい".into()));
        let blank = after(|| raw::set_string_with(" ", NoClear).unwrap());
        assert_eq!(blank, Copied::Other);
        assert_eq!(after(|| {}), Copied::Empty);
    }

    /// What Pinohub writes (a picture from another device) is read back with the same pixels, so it is known and not
    /// sent back.
    #[test]
    fn a_picture_pinohub_writes_is_read_back_as_it_is() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // With pixels which are half and fully transparent
        let rgba: Vec<u8> = (0..16u8 * 4).map(|i| i.wrapping_mul(37)).collect();
        arboard::Clipboard::new()
            .unwrap()
            .set_image(arboard::ImageData {
                width: 4,
                height: 4,
                bytes: rgba.as_slice().into(),
            })
            .unwrap();
        let Copied::Picture(p) = read().unwrap().0 else {
            panic!("no picture")
        };
        assert_eq!(super::super::pixels(&p.bytes), Some((4, 4, rgba)));
    }

    #[test]
    fn what_is_marked_not_to_be_kept_is_not_read() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        for (name, value, kept) in [
            ("ExcludeClipboardContentFromMonitorProcessing", 0u32, false),
            ("Clipboard Viewer Ignore", 0, false),
            ("CanIncludeInClipboardHistory", 0, false),
            ("CanUploadToCloudClipboard", 0, false),
            ("CanIncludeInClipboardHistory", 1, true),
            ("CanUploadToCloudClipboard", 1, true),
        ] {
            let copied = after(|| {
                raw::set_string_with("secret", NoClear).unwrap();
                put(name, &value.to_le_bytes());
            });
            let expected = if kept {
                Copied::Text("secret".into())
            } else {
                Copied::Private
            };
            assert_eq!(copied, expected, "{name} {value}");
        }
    }

    #[test]
    fn the_end_of_a_png_block_is_cut() {
        let mut block = png();
        block.extend([0xAB; 40]);
        assert_eq!(png_only(block), png());
        assert_eq!(png_only(png()), png());
        assert_eq!(png_only(vec![1, 2, 3]), vec![1, 2, 3]);
    }
}
