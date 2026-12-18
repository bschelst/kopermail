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

/// The frames of a moving gif, scaled like the still picture, with how long each stays
pub(crate) type Moving = Arc<Vec<(RgbaImage, image::Delay)>>;

/// A decoded picture: the (maybe smaller) pixels and the size of the original. A moving
/// gif has its frames too, `pixels` is then the first one (for copy, save and the size)
pub(crate) struct Decoded {
    pub pixels: Arc<RgbaImage>,
    pub orig: (u32, u32),
    pub moving: Option<Moving>,
}

/// most frames of a moving gif, a longer one shows still
const MAX_FRAMES: usize = 600;
/// longest side of a frame of a moving gif: all frames are in memory at once
const MAX_MOVING_SIDE: u32 = 1600;
/// memory for all frames together, the texture makes one copy more of it
const MAX_MOVING_BYTES: u64 = 96 * 1024 * 1024;
/// pixels the decoder may paint over all frames together: each frame is a whole canvas,
/// a huge canvas with many tiny frames was seconds of work for nothing
const MAX_MOVING_WORK: u64 = 400_000_000;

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
        moving: gif_frames(bytes),
    })
}

/// The frames of a gif that moves. None for a still one, a broken one, or one that
/// needs too much memory: that shows as a still picture like before
fn gif_frames(bytes: &[u8]) -> Option<Moving> {
    use image::{AnimationDecoder as _, ImageDecoder as _};
    if image::guess_format(bytes).ok()? != image::ImageFormat::Gif {
        return None;
    }
    let mut decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    decoder.set_limits(limits).ok()?;
    let (w, h) = decoder.dimensions();
    let (fw, fh) = capped(w, h, MAX_MOVING_SIDE);
    let frame_bytes = u64::from(fw) * u64::from(fh) * 4;
    let canvas = u64::from(w) * u64::from(h);
    let mut out = Vec::new();
    let (mut total, mut work) = (0u64, 0u64);
    for frame in decoder.into_frames() {
        total += frame_bytes;
        work += canvas;
        if out.len() >= MAX_FRAMES || total > MAX_MOVING_BYTES || work > MAX_MOVING_WORK {
            tracing::info!("moving gif too long or too big, shown still");
            return None;
        }
        let frame = frame.ok()?;
        let delay = playable(frame.delay());
        let mut buf = frame.into_buffer();
        if buf.dimensions() != (fw, fh) {
            buf = image::imageops::resize(&buf, fw, fh, image::imageops::FilterType::Triangle);
        }
        out.push((buf, delay));
    }
    (out.len() > 1).then(|| Arc::new(out))
}

/// A delay of 0-10 ms means "as fast as you can" in old gifs, browsers show those at
/// 100 ms. Without this such a gif spun and took a whole core
fn playable(delay: image::Delay) -> image::Delay {
    let (n, d) = delay.numer_denom_ms();
    if d == 0 || n / d <= 10 {
        image::Delay::from_numer_denom_ms(100, 1)
    } else {
        delay
    }
}

/// the texture for `q` quarter turns clockwise. A moving gif gets all its frames,
/// gpui plays them (and not when the system asks for less motion)
pub(crate) fn texture(pixels: &RgbaImage, moving: Option<&Moving>, q: u8) -> Arc<RenderImage> {
    let frames = match moving {
        Some(m) => m
            .iter()
            .map(|(buf, delay)| image::Frame::from_parts(turned_bgra(buf, q), 0, 0, *delay))
            .collect(),
        None => vec![image::Frame::new(turned_bgra(pixels, q))],
    };
    Arc::new(RenderImage::new(frames))
}

fn turned_bgra(pixels: &RgbaImage, q: u8) -> RgbaImage {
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
    img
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
        assert!(d.moving.is_none());
        let t = texture(&d.pixels, None, 1);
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

    fn gif(frames: u8) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            for f in 0..frames {
                let img = RgbaImage::from_pixel(4, 2, image::Rgba([f * 60, 0, 0, 255]));
                let delay = image::Delay::from_numer_denom_ms(100, 1);
                enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay)).unwrap();
            }
        }
        out
    }

    #[test]
    fn a_moving_gif_keeps_its_frames_and_a_still_one_not() {
        let d = decode(&gif(3)).unwrap();
        let moving = d.moving.as_ref().expect("frames");
        assert_eq!(moving.len(), 3);
        let t = texture(&d.pixels, Some(moving), 1);
        assert_eq!(t.frame_count(), 3);
        // turned like the still one
        assert_eq!(t.size(2).width.0, 2);
        assert!(decode(&gif(1)).unwrap().moving.is_none());
        let fast = playable(image::Delay::from_numer_denom_ms(0, 1));
        assert_eq!(fast, image::Delay::from_numer_denom_ms(100, 1));
        let slow = image::Delay::from_numer_denom_ms(80, 1);
        assert_eq!(playable(slow), slow);
    }
}
