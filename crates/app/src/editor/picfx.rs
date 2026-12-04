// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Border, shadow, 3d frame and round corners of a picture, drawn into its pixels. Many
//! mail programs (outlook on the desktop, gmail in places) skip box-shadow and
//! border-radius, a picture with the effect in it looks the same everywhere. The editor
//! shows the same baked picture, so what you see is what goes out.
//!
//! All sizes here are css px, the pixels are that times `ratio` (2 for sharp screens).

use image::{
    DynamicImage, ImageDecoder, ImageFormat, Rgba, RgbaImage, imageops::FilterType,
    metadata::Orientation,
};
use richtext::ImageFx;

/// a picture is not shown higher than this, like outlook
pub const MAX_IMAGE_HEIGHT: f32 = 480.;
/// width of the 3d frame
const BEVEL: f32 = 8.;
const RADIUS: f32 = 14.;
const SHADOW_DX: f32 = 5.;
const SHADOW_DY: f32 = 5.;
const SHADOW_SIGMA: f32 = 4.5;
const SHADOW_ALPHA: f32 = 0.5;
/// the blur is gone after this many sigma
const SHADOW_REACH: f32 = 2.6;
/// colours of the 3d frame: a light grey with a lit and a dark side
const FRAME: [f32; 3] = [206., 206., 206.];
const FRAME_LIT: [f32; 3] = [252., 252., 252.];
const FRAME_DARK: [f32; 3] = [112., 112., 112.];
/// pixels per css px of a sent picture at most, sharp on a hidpi screen
pub const SEND_RATIO: f32 = 2.;
/// a bigger picture is not decoded for an effect, it would eat the memory
const MAX_SOURCE_PIXELS: u64 = 40_000_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Room around the box for the shadow, more at the bottom right where it falls.
pub fn shadow_margins(fx: &ImageFx) -> Margins {
    if !fx.shadow {
        return Margins {
            left: 0.,
            top: 0.,
            right: 0.,
            bottom: 0.,
        };
    }
    let reach = (SHADOW_SIGMA * SHADOW_REACH).ceil();
    Margins {
        left: (reach - SHADOW_DX).max(0.),
        top: (reach - SHADOW_DY).max(0.),
        right: reach + SHADOW_DX,
        bottom: reach + SHADOW_DY,
    }
}

/// border plus 3d frame, on each side of the picture
pub fn frame_width(fx: &ImageFx) -> f32 {
    fx.border.px() as f32 + if fx.bevel { BEVEL } else { 0. }
}

/// What the effect adds to the width and the height.
pub fn extra(fx: Option<&ImageFx>) -> (f32, f32) {
    let Some(fx) = fx else { return (0., 0.) };
    let m = shadow_margins(fx);
    let f = 2. * frame_width(fx);
    (f + m.left + m.right, f + m.top + m.bottom)
}

/// Size of the picture itself: its percentage, then smaller when the box would not fit
/// in `avail` or is higher than MAX_IMAGE_HEIGHT. Never bigger than it is.
pub fn image_size(nat_w: f32, nat_h: f32, fx: Option<&ImageFx>, avail: f32) -> (f32, f32) {
    let (nat_w, nat_h) = (nat_w.max(1.), nat_h.max(1.));
    let pct = fx.map_or(100., |f| f32::from(f.scale.clamp(1, 100)));
    let (w, h) = (nat_w * pct / 100., nat_h * pct / 100.);
    let (ew, _) = extra(fx);
    let room = (avail - ew).max(16.);
    let s = (room / w).min(MAX_IMAGE_HEIGHT / h).min(1.);
    ((w * s).max(1.), (h * s).max(1.))
}

/// Size of the whole box with frame and shadow, for a picture of `w` x `h`.
pub fn box_size(w: f32, h: f32, fx: Option<&ImageFx>) -> (f32, f32) {
    let (ew, eh) = extra(fx);
    (w + ew, h + eh)
}

/// Signed distance to a rectangle with round corners, negative inside.
fn sdf(px: f32, py: f32, r: [f32; 4], radius: f32) -> f32 {
    let (cx, cy) = ((r[0] + r[2]) / 2., (r[1] + r[3]) / 2.);
    let (hw, hh) = ((r[2] - r[0]) / 2., (r[3] - r[1]) / 2.);
    let qx = (px - cx).abs() - hw + radius;
    let qy = (py - cy).abs() - hh + radius;
    let outside = (qx.max(0.).powi(2) + qy.max(0.).powi(2)).sqrt();
    outside + qx.max(qy).min(0.) - radius
}

/// normal cdf, close enough for a soft shadow
fn phi(x: f32) -> f32 {
    // Abramowitz and Stegun 7.1.26 on erf
    let z = x / std::f32::consts::SQRT_2;
    let t = 1. / (1. + 0.327_591_1 * z.abs());
    let y = 1.
        - (((((1.061_405_4 * t - 1.453_152_1) * t) + 1.421_413_8) * t - 0.284_496_74) * t
            + 0.254_829_6)
            * t
            * (-z * z).exp();
    0.5 * (1. + if z >= 0. { y } else { -y })
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn rgb_of(c: u32) -> [f32; 3] {
    [
        ((c >> 16) & 0xff) as f32,
        ((c >> 8) & 0xff) as f32,
        (c & 0xff) as f32,
    ]
}

struct Geo {
    ratio: f32,
    /// outer box: border, frame and picture
    outer: [f32; 4],
    radius: f32,
    /// the picture
    inner: [f32; 4],
    inner_radius: f32,
    border: f32,
    bevel: f32,
}

impl Geo {
    /// colour of the frame at this depth into the box (border, then the 3d frame)
    fn frame_color(&self, fx: &ImageFx, x: f32, y: f32, depth: f32) -> [f32; 3] {
        if depth < self.border || self.bevel <= 0. {
            return rgb_of(fx.border_color);
        }
        // which way the edge faces: the light comes from the top left
        let e = 0.5;
        let nx = sdf(x + e, y, self.outer, self.radius) - sdf(x - e, y, self.outer, self.radius);
        let ny = sdf(x, y + e, self.outer, self.radius) - sdf(x, y - e, self.outer, self.radius);
        let len = (nx * nx + ny * ny).sqrt().max(1e-4);
        let lit = -(nx + ny) / len * std::f32::consts::FRAC_1_SQRT_2;
        let t = ((depth - self.border) / self.bevel).clamp(0., 1.);
        // raised outside, a small sunken lip against the picture, like a frame
        let shade = if t < 0.7 {
            lit * (1. - 0.45 * t / 0.7)
        } else {
            -lit * 0.75
        };
        if shade >= 0. {
            mix(FRAME, FRAME_LIT, shade)
        } else {
            mix(FRAME, FRAME_DARK, -shade)
        }
    }
}

/// Draws the effect around `src`, the picture already at its pixel size (css size times
/// `ratio`). Without an effect it comes back as it is.
pub fn bake(src: &RgbaImage, fx: &ImageFx, ratio: f32) -> RgbaImage {
    if !fx.draws() {
        return src.clone();
    }
    let r = ratio.max(0.25);
    let m = shadow_margins(fx);
    let fw = frame_width(fx) * r;
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    let ox = m.left * r;
    let oy = m.top * r;
    let outer = [ox, oy, ox + sw + 2. * fw, oy + sh + 2. * fw];
    let radius = if fx.rounded {
        (RADIUS * r)
            .min((outer[2] - outer[0]) / 4.)
            .min((outer[3] - outer[1]) / 4.)
    } else {
        0.
    };
    let g = Geo {
        ratio: r,
        outer,
        radius,
        inner: [outer[0] + fw, outer[1] + fw, outer[2] - fw, outer[3] - fw],
        inner_radius: (radius - fw).max(0.),
        border: fx.border.px() as f32 * r,
        bevel: if fx.bevel { BEVEL * r } else { 0. },
    };
    let out_w = (outer[2] + m.right * r).ceil().max(1.) as u32;
    let out_h = (outer[3] + m.bottom * r).ceil().max(1.) as u32;
    RgbaImage::from_fn(out_w, out_h, |x, y| pixel(src, fx, &g, x, y))
}

fn pixel(src: &RgbaImage, fx: &ImageFx, g: &Geo, x: u32, y: u32) -> Rgba<u8> {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let d = sdf(px, py, g.outer, g.radius);
    let cover = (0.5 - d).clamp(0., 1.);
    let shadow = if fx.shadow {
        let ds = sdf(
            px - SHADOW_DX * g.ratio,
            py - SHADOW_DY * g.ratio,
            g.outer,
            g.radius,
        );
        SHADOW_ALPHA * (1. - phi(ds / (SHADOW_SIGMA * g.ratio)))
    } else {
        0.
    };
    let (mut col, mut alpha) = ([0., 0., 0.], 0.);
    if cover > 0. {
        let di = sdf(px, py, g.inner, g.inner_radius);
        let img_cover = (0.5 - di).clamp(0., 1.);
        let (ic, ia) = if img_cover > 0. {
            let sx = ((px - g.inner[0]).floor().max(0.) as u32).min(src.width() - 1);
            let sy = ((py - g.inner[1]).floor().max(0.) as u32).min(src.height() - 1);
            let p = src.get_pixel(sx, sy).0;
            ([p[0] as f32, p[1] as f32, p[2] as f32], p[3] as f32 / 255.)
        } else {
            ([0., 0., 0.], 0.)
        };
        let has_frame = g.inner[0] > g.outer[0];
        let (fc, fa) = if has_frame && img_cover < 1. {
            (fx_frame(fx, g, px, py, -d), 1.)
        } else {
            ([0., 0., 0.], 0.)
        };
        // picture over the frame, both clipped by the outer shape
        let a = ia * img_cover + fa * (1. - ia * img_cover);
        if a > 0. {
            col = std::array::from_fn(|i| {
                (ic[i] * ia * img_cover + fc[i] * fa * (1. - ia * img_cover)) / a
            });
        }
        alpha = a * cover;
    }
    // the box over its shadow, the shadow is black
    let out_a = alpha + shadow * (1. - alpha);
    if out_a <= 0. {
        return Rgba([0, 0, 0, 0]);
    }
    let k = alpha / out_a;
    Rgba([
        (col[0] * k).round().clamp(0., 255.) as u8,
        (col[1] * k).round().clamp(0., 255.) as u8,
        (col[2] * k).round().clamp(0., 255.) as u8,
        (out_a * 255.).round().clamp(0., 255.) as u8,
    ])
}

fn fx_frame(fx: &ImageFx, g: &Geo, x: f32, y: f32, depth: f32) -> [f32; 3] {
    g.frame_color(fx, x, y, depth.max(0.))
}

fn decoder(bytes: &[u8]) -> Option<impl ImageDecoder + '_> {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()
}

/// turned a quarter: width and height swap places
fn swaps(o: Orientation) -> bool {
    matches!(
        o,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// Pixel size of a picture as it is meant to stand: a phone photo has its turn in the
/// exif, the size is after that turn. None when it is no picture we can read.
pub fn oriented_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut d = decoder(bytes)?;
    let (w, h) = d.dimensions();
    let o = d.orientation().unwrap_or(Orientation::NoTransforms);
    Some(if swaps(o) { (h, w) } else { (w, h) })
}

/// The pixels with the exif turn done, the baked file has no exif anymore. None for a
/// file that can not be read or is too big.
fn decode_oriented(bytes: &[u8]) -> Option<DynamicImage> {
    let mut d = decoder(bytes)?;
    let (w, h) = d.dimensions();
    if u64::from(w) * u64::from(h) > MAX_SOURCE_PIXELS {
        return None;
    }
    let o = d.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(d).ok()?;
    img.apply_orientation(o);
    Some(img)
}

/// A baked picture ready for the mail.
pub struct Baked {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub content_type: &'static str,
    /// pixels
    pub width: u32,
    pub height: u32,
    /// css px of the whole box, for the width and height on the img
    pub css: (u32, u32),
}

/// The original file with the effect in it, the picture `w` x `h` css px big. None
/// when there is no effect to draw or the file can not be read.
pub fn bake_bytes(original: &[u8], fx: &ImageFx, w: f32, h: f32, max_ratio: f32) -> Option<Baked> {
    if !fx.draws() || w < 1. || h < 1. {
        return None;
    }
    // a moving gif keeps only its first frame here, accepted: an effect on one is rare
    let img = decode_oriented(original)?;
    let (nw, nh) = (img.width(), img.height());
    let ratio = (nw as f32 / w).clamp(1., max_ratio.max(1.));
    let (tw, th) = (
        (w * ratio).round().max(1.) as u32,
        (h * ratio).round().max(1.) as u32,
    );
    let src = if (tw, th) == (nw, nh) {
        img.to_rgba8()
    } else {
        img.resize_exact(tw, th, FilterType::CatmullRom).to_rgba8()
    };
    let has_alpha = img.color().has_alpha();
    let out = bake(&src, fx, ratio);
    let (bw, bh) = box_size(w, h, Some(fx));
    let css = (bw.round().max(1.) as u32, bh.round().max(1.) as u32);
    let (width, height) = out.dimensions();
    let mut bytes = Vec::new();
    // a photo with only a frame stays a jpeg, see-through edges need a png
    let (format, ext, content_type) = if fx.shadow || fx.rounded || has_alpha {
        (ImageFormat::Png, "png", "image/png")
    } else {
        (ImageFormat::Jpeg, "jpg", "image/jpeg")
    };
    let encoded = if format == ImageFormat::Jpeg {
        let rgb = DynamicImage::ImageRgba8(out).to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90).encode_image(&rgb)
    } else {
        out.write_to(&mut std::io::Cursor::new(&mut bytes), format)
    };
    encoded.ok()?;
    Some(Baked {
        bytes,
        ext,
        content_type,
        width,
        height,
        css,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use richtext::Border;

    fn photo(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 3) as u8, (y * 3) as u8, 160, 255]))
    }

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut b = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut b), ImageFormat::Png)
            .unwrap();
        b
    }

    #[test]
    fn no_effect_no_change() {
        let src = photo(40, 30);
        let fx = ImageFx {
            scale: 50,
            ..ImageFx::default()
        };
        assert_eq!(bake(&src, &fx, 1.), src);
        assert!(bake_bytes(&png(&src), &fx, 20., 15., 2.).is_none());
    }

    #[test]
    fn shadow_adds_margins_that_are_see_through() {
        let src = photo(60, 40);
        let fx = ImageFx {
            shadow: true,
            ..ImageFx::default()
        };
        let m = shadow_margins(&fx);
        assert!(m.right > m.left && m.bottom > m.top, "{m:?}");
        let out = bake(&src, &fx, 1.);
        assert_eq!(
            out.dimensions(),
            (
                (60. + m.left + m.right) as u32,
                (40. + m.top + m.bottom) as u32
            )
        );
        // far corner: nothing, under the bottom right of the picture: shadow, half dark
        assert_eq!(out.get_pixel(0, 0).0[3], 0);
        let under = out.get_pixel((m.left + 60. + 3.) as u32, (m.top + 40. + 3.) as u32);
        assert!(under.0[3] > 20 && under.0[3] < 255, "{under:?}");
        assert_eq!(&under.0[..3], &[0, 0, 0]);
        // the picture itself is untouched
        let inside = out.get_pixel(m.left as u32 + 10, m.top as u32 + 10);
        assert_eq!(inside, src.get_pixel(10, 10));
    }

    #[test]
    fn border_and_frame_go_around_the_picture() {
        let src = photo(30, 20);
        let fx = ImageFx {
            border: Border::Thick,
            border_color: 0x0000ff,
            bevel: true,
            ..ImageFx::default()
        };
        let out = bake(&src, &fx, 2.);
        let f = (frame_width(&fx) * 2.) as u32;
        assert_eq!(out.dimensions(), (30 + 2 * f, 20 + 2 * f));
        assert_eq!(out.get_pixel(0, 10).0, [0, 0, 255, 255]);
        // the frame is lit at the top left and darker at the bottom right
        let top = out.get_pixel(30, 6 + 2).0[0];
        let bottom = out.get_pixel(30, out.height() - 9).0[0];
        assert!(top > bottom + 60, "{top} {bottom}");
        assert_eq!(out.get_pixel(f + 5, f + 5), src.get_pixel(5, 5));
    }

    #[test]
    fn round_corners_are_cut_away() {
        let src = photo(80, 60);
        let fx = ImageFx {
            rounded: true,
            ..ImageFx::default()
        };
        let out = bake(&src, &fx, 1.);
        assert_eq!(out.dimensions(), (80, 60));
        assert_eq!(out.get_pixel(0, 0).0[3], 0);
        assert_eq!(out.get_pixel(79, 59).0[3], 0);
        assert_eq!(out.get_pixel(40, 30), src.get_pixel(40, 30));
    }

    #[test]
    fn bytes_have_the_right_size_and_type() {
        let original = png(&photo(400, 300));
        let fx = ImageFx {
            shadow: true,
            scale: 50,
            ..ImageFx::default()
        };
        let (w, h) = image_size(400., 300., Some(&fx), 1000.);
        assert_eq!((w, h), (200., 150.));
        let b = bake_bytes(&original, &fx, w, h, SEND_RATIO).unwrap();
        assert_eq!(b.content_type, "image/png");
        let (bw, bh) = box_size(w, h, Some(&fx));
        assert_eq!(b.css, (bw as u32, bh as u32));
        // 400 pixels for 200 css px: twice as sharp
        assert_eq!((b.width, b.height), (bw as u32 * 2, bh as u32 * 2));
        let back = image::load_from_memory(&b.bytes).unwrap();
        assert_eq!((back.width(), back.height()), (b.width, b.height));
        // only a frame on a photo: a jpeg
        let framed = ImageFx {
            bevel: true,
            ..ImageFx::default()
        };
        let mut jpg = Vec::new();
        DynamicImage::ImageRgba8(photo(100, 80))
            .to_rgb8()
            .write_to(&mut std::io::Cursor::new(&mut jpg), ImageFormat::Jpeg)
            .unwrap();
        let b = bake_bytes(&jpg, &framed, 100., 80., SEND_RATIO).unwrap();
        assert_eq!((b.ext, b.content_type), ("jpg", "image/jpeg"));
        assert!(bake_bytes(b"junk", &framed, 10., 10., 2.).is_none());
    }

    /// a jpeg with exif orientation 6 in it, like a phone photo held upright
    fn jpeg_turned(w: u32, h: u32) -> Vec<u8> {
        let mut jpg = Vec::new();
        DynamicImage::ImageRgba8(photo(w, h))
            .to_rgb8()
            .write_to(&mut std::io::Cursor::new(&mut jpg), ImageFormat::Jpeg)
            .unwrap();
        let mut app1 = vec![0xff, 0xe1, 0x00, 0x22];
        app1.extend_from_slice(b"Exif\0\0MM\0\x2a\0\0\0\x08");
        // one entry: 0x0112 orientation, a short, 6
        app1.extend_from_slice(&[0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        assert_eq!(app1.len(), 2 + 0x22);
        jpg.splice(2..2, app1);
        jpg
    }

    #[test]
    fn exif_turn_is_baked_in() {
        let jpg = jpeg_turned(40, 20);
        assert_eq!(oriented_size(&jpg), Some((20, 40)));
        let fx = ImageFx {
            bevel: true,
            ..ImageFx::default()
        };
        let b = bake_bytes(&jpg, &fx, 20., 40., SEND_RATIO).unwrap();
        // upright now: the same frame around it, 20 px higher than wide
        assert_eq!(b.height - b.width, 20, "{}x{}", b.width, b.height);
        let back = image::load_from_memory(&b.bytes).unwrap();
        assert!(back.height() > back.width());
        // a plain png has no turn
        assert_eq!(oriented_size(&png(&photo(40, 20))), Some((40, 20)));
    }

    #[test]
    fn size_is_capped_to_the_text_width() {
        let fx = ImageFx {
            bevel: true,
            ..ImageFx::default()
        };
        let (w, h) = image_size(2000., 1000., Some(&fx), 600.);
        let (bw, _) = box_size(w, h, Some(&fx));
        assert!((bw - 600.).abs() < 0.01, "{bw}");
        assert!((w / h - 2.).abs() < 0.01);
        // a small picture is never blown up
        assert_eq!(image_size(50., 40., None, 600.), (50., 40.));
    }

    /// Writes sample pictures to look at: PICFX_DUMP=dir cargo test -- --ignored dump
    #[test]
    #[ignore]
    fn dump_samples() {
        let Ok(dir) = std::env::var("PICFX_DUMP") else {
            return;
        };
        let src = RgbaImage::from_fn(360, 240, |x, y| {
            let sky = y < 150;
            if sky {
                Rgba([90 + (y / 3) as u8, 150 + (y / 3) as u8, 230, 255])
            } else {
                Rgba([60 + (x / 8) as u8, 140 - ((y - 150) / 2) as u8, 70, 255])
            }
        });
        let orig = png(&src);
        let all = [
            ("border", ImageFx { border: Border::Thick, border_color: 0x0f6cbd, ..ImageFx::default() }),
            ("shadow", ImageFx { shadow: true, ..ImageFx::default() }),
            ("bevel", ImageFx { bevel: true, ..ImageFx::default() }),
            ("rounded", ImageFx { rounded: true, ..ImageFx::default() }),
            ("all", ImageFx { border: Border::Thin, border_color: 0x404040, shadow: true, bevel: true, rounded: true, scale: 75 }),
        ];
        for (name, fx) in all {
            let (w, h) = image_size(360., 240., Some(&fx), 640.);
            let b = bake_bytes(&orig, &fx, w, h, SEND_RATIO).unwrap();
            std::fs::write(format!("{dir}/{name}.{}", b.ext), &b.bytes).unwrap();
        }
    }
}
