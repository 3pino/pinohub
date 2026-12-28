//! Each copy made on this PC, as it happens (Pinohub Clip, `clipsync`). What the app that copied marks as not to be
//! kept (a password manager) is said so, and not read further.
//!
//! The content is not read again and again: Windows has a number which grows with every change, Wayland and X11 tell of
//! a new owner. So a picture copied after another one is seen too.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// Whether the clipboard has changed and the watch has not told what is there yet.
#[cfg(target_os = "linux")]
pub use linux::unread;
#[cfg(windows)]
pub use windows::unread;

use image::ImageDecoder;
use resvg::{tiny_skia, usvg};

/// What one copy holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Copied {
    /// A text which is more than blanks.
    Text(String),
    /// A picture, as the file it is sent as.
    Picture(Picture),
    /// Marked by the app that copied it as not to be kept in a history.
    Private,
    /// The clipboard was emptied, or has no owner.
    Empty,
    /// What Pinohub does not send by itself (files in a file manager).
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

/// Whether a picture of this type can be put on the clipboard here ([`pixels`] reads it). HEIC and AVIF cannot.
pub fn reads(mime: &str) -> bool {
    let mime = mime.to_ascii_lowercase();
    let Some(name) = mime.strip_prefix("image/") else {
        return false;
    };
    matches!(
        name,
        "*" | "png"
            | "x-png"
            | "jpeg"
            | "jpg"
            | "pjpeg"
            | "bmp"
            | "x-bmp"
            | "x-ms-bmp"
            | "gif"
            | "webp"
            | "tiff"
            | "x-icon"
            | "vnd.microsoft.icon"
            | "svg+xml"
    )
}

/// The pixels of a picture (width, height, RGBA), whatever file they are in, the right way up; None when they cannot
/// be read here. An animation gives its first frame.
pub fn pixels(file: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if image::guess_format(file).is_err() {
        return drawing(file);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(file));
    let mut decoder = reader.with_guessed_format().ok()?.into_decoder().ok()?;
    // A photo says how it is turned (EXIF)
    let turned = decoder.orientation().ok();
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(turned) = turned {
        image.apply_orientation(turned);
    }
    let image = image.into_rgba8();
    Some((image.width(), image.height(), image.into_raw()))
}

/// The sizes an SVG is drawn at, as the screen draws it (lib/clipImage.ts): a small one is enlarged to the first on
/// its long edge (a vector has no pixels of its own), and no side is longer than the second.
const SVG_MIN_EDGE: f32 = 1024.0;
const MAX_EDGE: f32 = 16384.0;

/// The pixels of an SVG. Nothing outside the file is read.
fn drawing(file: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
        font: &fonts,
    };
    let tree = usvg::Tree::from_data(file, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    let scale = (SVG_MIN_EDGE / longest).max(1.0).min(MAX_EDGE / longest);
    let side = |length: f32| (length * scale).round().max(1.0) as u32;
    let mut picture = tiny_skia::Pixmap::new(side(size.width()), side(size.height()))?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut picture.as_mut());
    let (width, height) = (picture.width(), picture.height());
    Some((width, height, picture.take_demultiplied()))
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

    #[test]
    fn the_other_formats_are_read() {
        let image = image::RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([x as u8 * 80, y as u8 * 90, 7, 255])
        });
        for format in [
            image::ImageFormat::Gif,
            image::ImageFormat::WebP,
            image::ImageFormat::Tiff,
            image::ImageFormat::Ico,
        ] {
            let mut file = std::io::Cursor::new(Vec::new());
            image.write_to(&mut file, format).unwrap();
            assert_eq!(
                pixels(file.get_ref()),
                Some((3, 2, image.as_raw().clone())),
                "{format:?}"
            );
        }
    }

    #[test]
    fn a_photo_is_turned_as_it_says() {
        let image = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 0, 0]));
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let jpeg = jpeg.into_inner();
        // An EXIF block after the start of the file: orientation 6 (a quarter turn)
        let exif: &[u8] =
            b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let turned = [&jpeg[..2], exif, &jpeg[2..]].concat();
        let size = |file: &[u8]| pixels(file).map(|(w, h, _)| (w, h));
        assert_eq!(size(&jpeg), Some((8, 4)));
        assert_eq!(size(&turned), Some((4, 8)));
    }

    #[test]
    fn an_svg_is_drawn_large_enough_to_see() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="8">
            <rect width="8" height="8" fill="#ff0000"/></svg>"##;
        let (width, height, rgba) = pixels(svg).unwrap();
        assert_eq!((width, height), (1024, 512));
        // Opaque red on the left, nothing on the right
        assert_eq!(rgba[..4], [255, 0, 0, 255]);
        assert_eq!(rgba[(width as usize - 1) * 4..][..4], [0, 0, 0, 0]);
    }

    #[test]
    fn which_types_are_read() {
        for mime in [
            "image/png",
            "IMAGE/JPEG",
            "image/webp",
            "image/gif",
            "image/svg+xml",
        ] {
            assert!(reads(mime), "{mime}");
        }
        for mime in ["image/heic", "image/avif", "text/plain", ""] {
            assert!(!reads(mime), "{mime}");
        }
    }
}
