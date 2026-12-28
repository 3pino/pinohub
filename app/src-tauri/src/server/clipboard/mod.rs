//! Each copy made on this PC, as it happens (Pinohub Clip, `clipsync`). What the app that copied marks as not to be
//! kept (a password manager) is said so, and not read further.
//!
//! The content is not read again and again: Windows has a number which grows with every change, Wayland and X11 tell of
//! a new owner. So a picture copied after another one is seen too.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// What one copy holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Copied {
    /// A text which is more than blanks.
    Text(String),
    /// A picture, as the file it is sent as.
    Picture(Picture),
    /// Marked by the app that copied it as not to be kept in a history.
    Private,
    /// Nothing, or what Pinohub does not send by itself (files in a file manager).
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

impl Picture {
    /// The clip's file name (a copied picture has none of its own).
    pub fn name(&self) -> String {
        let ext = match self.mime {
            "image/jpeg" => "jpg",
            mime => mime.trim_start_matches("image/"),
        };
        format!("image.{ext}")
    }
}

/// The pixels of a picture (width, height, RGBA), whatever file they are in; None when they cannot be read here.
pub fn pixels(file: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let image = image::load_from_memory(file).ok()?.into_rgba8();
    Some((image.width(), image.height(), image.into_raw()))
}

/// A bitmap file as a PNG one: the same pixels, far smaller.
fn png_of(bitmap: &[u8]) -> Result<Picture, String> {
    let image = image::load_from_memory_with_format(bitmap, image::ImageFormat::Bmp)
        .map_err(|e| format!("cannot read the bitmap: {e}"))?;
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| format!("cannot make a PNG: {e}"))?;
    Ok(Picture {
        mime: "image/png",
        bytes: png.into_inner(),
    })
}

/// Watches the clipboard on a thread of its own while pinohub runs. `seen` is called with each copy; its second value:
/// it was there already when the watching began, so it is not a new one.
pub fn watch(seen: impl FnMut(Copied, bool) + Send + 'static) {
    let started = std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            #[cfg(windows)]
            windows::run(seen);
            #[cfg(target_os = "linux")]
            linux::run(seen);
        });
    if let Err(e) = started {
        crate::diag::warn("clip", &format!("cannot watch the clipboard: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_becomes_a_png_with_the_same_pixels() {
        let image = image::RgbImage::from_fn(3, 2, |x, y| image::Rgb([x as u8, y as u8, 7]));
        let mut bmp = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
        let png = png_of(bmp.get_ref()).unwrap();
        assert_eq!(png.mime, "image/png");
        assert_eq!(png.name(), "image.png");
        assert_eq!(pixels(&png.bytes), pixels(bmp.get_ref()));
        assert_eq!(pixels(b"not a picture"), None);
    }
}
