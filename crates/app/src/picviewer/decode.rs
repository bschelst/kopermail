// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Decode a picture once, in the background: never bigger than MAX_SIDE so the
//! texture stays small, turned with the quarter turns, in the BGRA of gpui.

use std::sync::Arc;

use gpui::RenderImage;
use image::{DynamicImage, RgbaImage};

/// the longest side of the texture, a bigger picture is scaled down once
pub(crate) const MAX_SIDE: u32 = 4096;

/// A decoded picture: the (maybe smaller) pixels and the size of the original.
pub(crate) struct Decoded {
    pub pixels: Arc<RgbaImage>,
    pub orig: (u32, u32),
}

/// the size to scale to so the longest side is at most `max`, aspect kept
pub(crate) fn capped(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max || w == 0 || h == 0 {
        return (w, h);
    }
    let k = max as f64 / w.max(h) as f64;
    (
        ((w as f64 * k).round() as u32).max(1),
        ((h as f64 * k).round() as u32).max(1),
    )
}

/// biggest side a attached picture may have before it is decoded at all
const MAX_DECODE_SIDE: u32 = 16_384;
/// memory one decode may take
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) fn decode(bytes: &[u8]) -> anyhow::Result<Decoded> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    // a small file from a sender can say it is 60000x60000, own limits iso the defaults
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let img = reader.decode()?;
    let orig = (img.width(), img.height());
    let (w, h) = capped(orig.0, orig.1, MAX_SIDE);
    let img = if (w, h) != orig {
        img.resize_exact(w, h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    Ok(Decoded {
        pixels: Arc::new(img.into_rgba8()),
        orig,
    })
}

/// the texture for `q` quarter turns clockwise
pub(crate) fn texture(pixels: &RgbaImage, q: u8) -> Arc<RenderImage> {
    let mut img = match q % 4 {
        1 => image::imageops::rotate90(pixels),
        2 => image::imageops::rotate180(pixels),
        3 => image::imageops::rotate270(pixels),
        _ => pixels.clone(),
    };
    // gpui wants BGRA
    for px in img.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}

/// the picture as png, for Copy when it came as another format
pub(crate) fn png_of(pixels: &RgbaImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    DynamicImage::ImageRgba8(pixels.clone())
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// is this file name one the viewer shows
pub(crate) fn is_picture_name(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "jpe" | "gif" | "webp" | "bmp")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, _| image::Rgba([x as u8, 10, 200, 255]));
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn cap_keeps_the_aspect() {
        assert_eq!(capped(100, 50, 4096), (100, 50));
        assert_eq!(capped(8192, 4096, 4096), (4096, 2048));
        assert_eq!(capped(1000, 10_000, 1000), (100, 1000));
        assert_eq!(capped(0, 10, 5), (0, 10));
    }

    #[test]
    fn decodes_and_turns() {
        let d = decode(&png(6, 3)).unwrap();
        assert_eq!(d.orig, (6, 3));
        assert_eq!(d.pixels.dimensions(), (6, 3));
        let t = texture(&d.pixels, 1);
        assert_eq!(t.size(0).width.0, 3);
        assert_eq!(t.size(0).height.0, 6);
        // a red channel swap: the blue of the png is first now
        assert_eq!(t.as_bytes(0).unwrap()[0], 200);
        assert!(png_of(&d.pixels).is_some());
    }

    #[test]
    fn junk_is_an_error_not_a_crash() {
        assert!(decode(b"not a picture").is_err());
        assert!(decode(&[]).is_err());
    }

    #[test]
    fn picture_names() {
        assert!(is_picture_name("a.PNG"));
        assert!(is_picture_name("photo.jpeg"));
        assert!(is_picture_name("x.webp"));
        assert!(!is_picture_name("plan.pdf"));
        assert!(!is_picture_name("png"));
        assert!(!is_picture_name("a.svg"));
    }
}
