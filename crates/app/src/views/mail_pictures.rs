// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Right click on a picture in a drawn mail: view, copy or save it. A double click
//! shows it in the viewer. The native drawn mail knows where its pictures are, for a
//! mail the browser drew its own picture boxes say it.

use lang::tr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use gpui::{Context, Image, ImageFormat, Pixels, Point, Window};
use htmldraw::Item;

use crate::mail_view::{Drawn, Native};
use crate::state::Shell;

/// The html of a mail the browser drew, and where its pictures are: laid out once on
/// the side by the new engine, so a double click finds the picture there too.
#[derive(Default)]
pub struct SideLayout {
    page: Option<Arc<String>>,
    laid: OnceLock<Arc<Native>>,
    started: AtomicBool,
}

impl SideLayout {
    pub fn new(page: Option<Arc<String>>) -> Self {
        Self { page, ..Self::default() }
    }
}

/// the html when it has a picture in it, else nothing is kept
pub fn keep_page(html: &str) -> Option<Arc<String>> {
    let has = html.as_bytes().windows(4).any(|w| w.eq_ignore_ascii_case(b"<img"));
    has.then(|| Arc::new(html.to_owned()))
}

impl Drawn {
    /// where the pictures of this mail are: its own elements, or the side layout
    pub fn picture_map(&self) -> Option<&Native> {
        self.native.as_ref().or_else(|| self.side.laid.get().map(|n| &**n))
    }

    /// Where the hand cursor goes: the boxes of the browser when it drew the mail, they
    /// are where the pictures are seen
    pub fn hand_boxes(&self, w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
        if self.native.is_none() && !self.mail.pictures.is_empty() {
            return browser_boxes(&self.mail.pictures, w, h);
        }
        self.picture_map().map(|n| picture_boxes(&n.items, w, h)).unwrap_or_default()
    }

    /// The own copy of the picture under a point (css px), for copy and save. For a
    /// browser drawn mail only when the side layout has the same picture.
    pub fn picture_under(&self, x: f32, y: f32) -> Option<Arc<Image>> {
        let n = self.picture_map()?;
        let i = if self.native.is_none() && !self.mail.pictures.is_empty() {
            same_picture(&n.items, &box_at(&self.mail.pictures, x, y)?)?
        } else {
            picture_at(&n.items, x, y)?
        };
        n.pictures.get(i).cloned()
    }

    /// The link under a point (css px), the last one when boxes overlap. The right click
    /// asks this, the hover state is gone often when the menu gets build
    pub fn link_under(&self, x: f32, y: f32) -> Option<String> {
        link_at(&self.mail.links, x, y)
    }
}

/// The url of the link box that holds the point, the top (last drawn) one first.
pub fn link_at(links: &[session::LinkBox], x: f32, y: f32) -> Option<String> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    links
        .iter()
        .rev()
        .find(|l| x >= l.x && x < l.x + l.w && y >= l.y && y < l.y + l.h)
        .map(|l| l.url.clone())
}

/// The picture under a point of the page (css px), the top one when they overlap.
pub fn picture_at(items: &[Item], x: f32, y: f32) -> Option<usize> {
    items.iter().rev().find_map(|it| match it {
        Item::Image {
            x: px,
            y: py,
            w,
            h,
            picture,
        } if x >= *px && x <= px + w && y >= *py && y <= py + h => Some(*picture),
        _ => None,
    })
}

/// is the point (css px) on a link of the mail. A picture in a link keeps the link, a
/// click there opens no viewer
pub fn on_link(links: &[session::LinkBox], x: f32, y: f32) -> bool {
    links.iter().any(|l| x >= l.x && x <= l.x + l.w && y >= l.y && y <= l.y + l.h)
}

/// The browser box of the picture under a point, the top one when they overlap.
pub fn box_at(boxes: &[session::PictureBox], x: f32, y: f32) -> Option<session::PictureBox> {
    boxes
        .iter()
        .rev()
        .find(|b| x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h)
        .copied()
}

/// size difference (css px) still seen as the same picture
const SAME_SIZE: f32 = 2.;

/// The picture of the side layout that is the browser picture `b`: same size, the
/// nearest one when more have that size. The place itself can differ, that is the bug
/// this is for.
pub fn same_picture(items: &[Item], b: &session::PictureBox) -> Option<usize> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::Image { x, y, w, h, picture }
                if (w - b.w).abs() <= SAME_SIZE && (h - b.h).abs() <= SAME_SIZE =>
            {
                Some(((x - b.x).abs() + (y - b.y).abs(), *picture))
            }
            _ => None,
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
}

/// biggest cut out (device px a side), a wrong box can not ask for a giant buffer
const MAX_CUT: u32 = 8_000;

/// The box `b` (css px) out of the drawn mail png as its own png. Reads the rows one by
/// one and keeps only the ones of the box: the whole mail decoded was 200 MB.
pub fn cut_out(png_bytes: &[u8], css_width: u32, b: &session::PictureBox) -> anyhow::Result<Vec<u8>> {
    use anyhow::{Context as _, bail};
    let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().context("the drawn mail is no png")?;
    let (pw, ph, interlaced) = {
        let i = reader.info();
        (i.width, i.height, i.interlaced)
    };
    if interlaced || css_width == 0 {
        bail!("drawn mail can not be read by row");
    }
    let channels = match reader.output_color_type().0 {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        other => bail!("drawn mail in {other:?}"),
    };
    let scale = pw as f32 / css_width as f32;
    let px = |v: f32, max: u32| ((v * scale).round().max(0.) as u32).min(max);
    let (x0, y0) = (px(b.x, pw), px(b.y, ph));
    let (x1, y1) = (px(b.x + b.w, pw), px(b.y + b.h, ph));
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if w == 0 || h == 0 || w > MAX_CUT || h > MAX_CUT {
        bail!("picture box {w}x{h} does not fit the drawn mail");
    }
    let mut out = image::RgbaImage::new(w, h);
    for row_y in 0..y1 {
        let row = reader.next_row()?.context("drawn mail ended early")?;
        if row_y < y0 {
            continue;
        }
        let data = row.data();
        for cx in 0..w {
            let at = (x0 + cx) as usize * channels;
            let Some(p) = data.get(at..at + channels) else { break };
            let rgba = match channels {
                4 => [p[0], p[1], p[2], p[3]],
                3 => [p[0], p[1], p[2], 255],
                2 => [p[0], p[0], p[0], p[1]],
                _ => [p[0], p[0], p[0], 255],
            };
            out.put_pixel(cx, row_y - y0, image::Rgba(rgba));
        }
    }
    let mut png_out = Vec::new();
    out.write_to(&mut std::io::Cursor::new(&mut png_out), image::ImageFormat::Png)?;
    Ok(png_out)
}

/// a picture shown smaller than this is a spacer or a counter, not in the row
const TINY: f32 = 12.;

/// Where the pictures are on the page (x, y, w, h), kept inside the page of `w` by
/// `h`, tiny ones left out: they get the hand cursor.
pub fn picture_boxes(items: &[Item], w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
    let raw = items.iter().filter_map(|it| match it {
        Item::Image { x, y, w, h, .. } => Some((*x, *y, *w, *h)),
        _ => None,
    });
    hand_boxes(raw, w, h)
}

/// The same for the boxes the browser gave.
pub fn browser_boxes(boxes: &[session::PictureBox], w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
    hand_boxes(boxes.iter().map(|b| (b.x, b.y, b.w, b.h)), w, h)
}

fn hand_boxes(
    raw: impl Iterator<Item = (f32, f32, f32, f32)>,
    w: f32,
    h: f32,
) -> Vec<(f32, f32, f32, f32)> {
    raw.filter(|(_, _, iw, ih)| *iw >= TINY && *ih >= TINY)
        .filter_map(|(x, y, iw, ih)| {
            let (x0, y0) = (x.clamp(0., w), y.clamp(0., h));
            let (x1, y1) = ((x + iw).clamp(0., w), (y + ih).clamp(0., h));
            (x1 - x0 >= 1. && y1 - y0 >= 1.).then_some((x0, y0, x1 - x0, y1 - y0))
        })
        .collect()
}

/// The pictures of a mail for the viewer in reading order, tiny ones left out (the
/// clicked one always in), and where `clicked` is in that row.
pub fn viewer_order(items: &[Item], clicked: usize) -> (Vec<usize>, usize) {
    let mut row: Vec<usize> = Vec::new();
    for it in items {
        if let Item::Image { w, h, picture, .. } = it
            && (*picture == clicked || (*w >= TINY && *h >= TINY))
            && !row.contains(picture)
        {
            row.push(*picture);
        }
    }
    if !row.contains(&clicked) {
        row.insert(0, clicked);
    }
    let ix = row.iter().position(|p| *p == clicked).unwrap_or(0);
    (row, ix)
}

fn extension(f: ImageFormat) -> &'static str {
    match f {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        ImageFormat::Pnm => "pnm",
    }
}

impl Shell {
    /// A mail the browser drew: lay it out on the side once, in the background.
    pub(crate) fn lay_out_side(&self, d: &Arc<Drawn>) {
        let Some(page) = d.side.page.clone() else { return };
        if d.native.is_some() || d.side.started.swap(true, Ordering::Relaxed) {
            return;
        }
        let (d, width) = (d.clone(), crate::mail_zoom::css_width(d.asked, d.zoom));
        self.rt.spawn_blocking(move || match htmldraw::layout(&page, width) {
            Ok(mut p) => {
                crate::mail_zoom::scale_items(&mut p.items, d.zoom);
                let pictures = p
                    .pictures
                    .into_iter()
                    .map(|x| {
                        let png = Arc::try_unwrap(x.png).unwrap_or_else(|a| (*a).clone());
                        Arc::new(Image::from_bytes(ImageFormat::Png, png))
                    })
                    .collect();
                let _ = d.side.laid.set(Arc::new(Native { items: p.items, pictures }));
            }
            Err(e) => tracing::debug!("side layout of the pictures: {e:#}"),
        });
    }

    /// A click on the drawn mail: the picture under it big, but not when a link is on
    /// it (the link opens then). False when nothing was opened.
    pub(crate) fn picture_click(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.show_picture_at(pos, true, window, cx)
    }

    /// The picture under `pos` (window px) of the drawn mail goes to the viewer with
    /// the other pictures of the mail. False when there is no picture there, or a link
    /// when `skip_links`.
    pub(crate) fn show_picture_at(
        &mut self,
        pos: Point<Pixels>,
        skip_links: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(d) = self.mail_view.current().filter(|_| !self.mail_view.text_only).cloned() else {
            return false;
        };
        let Some(origin) = self.find.page_origin.get() else {
            return false;
        };
        let at = pos - origin;
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        if skip_links && on_link(&d.mail.links, x, y) {
            return false;
        }
        // drawn by the own engine: its own map is right
        if let Some(n) = d.native.as_ref() {
            return self.open_from_map(n, picture_at(&n.items, x, y), window, cx);
        }
        // drawn by the browser: its own boxes say where the pictures are. The side
        // layout can put them else where (a table did), then a click missed
        let Some(b) = box_at(&d.mail.pictures, x, y) else {
            // a mail from before the boxes were kept: only the side layout
            let Some(n) = d.side.laid.get() else { return false };
            return self.open_from_map(n, picture_at(&n.items, x, y), window, cx);
        };
        if let Some(n) = d.side.laid.get()
            && let Some(i) = same_picture(&n.items, &b)
        {
            return self.open_from_map(n, Some(i), window, cx);
        }
        self.open_cut_out(d.image.clone(), d.mail.width, b, window, cx);
        true
    }

    /// The picture `i` of a laid out mail to the viewer, with the others of the mail.
    fn open_from_map(
        &mut self,
        n: &Native,
        i: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(i) = i else { return false };
        let (row, ix) = viewer_order(&n.items, i);
        let pics: Vec<crate::picviewer::ViewerPic> = row
            .iter()
            .filter_map(|p| n.pictures.get(*p))
            .enumerate()
            .map(|(k, img)| crate::picviewer::ViewerPic {
                name: format!("picture-{}.{}", k + 1, extension(img.format)),
                source: crate::picviewer::PicSource::Bytes(Arc::new(img.bytes.clone())),
            })
            .collect();
        (self.mail_drag, self.mail_pts, self.mail_dragged) = (None, None, false);
        self.open_viewer(pics, ix, window, cx);
        true
    }

    /// No own copy of the picture: cut it out of the drawn mail, what is seen is shown.
    /// In the background, a long mail is a big png.
    fn open_cut_out(
        &mut self,
        page: Arc<Image>,
        css_width: u32,
        b: session::PictureBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.mail_drag, self.mail_pts, self.mail_dragged) = (None, None, false);
        let work = cx
            .background_executor()
            .spawn(async move { cut_out(&page.bytes, css_width, &b) });
        cx.spawn_in(window, async move |this, cx| {
            let png = match work.await {
                Ok(png) => png,
                Err(e) => {
                    tracing::info!("picture out of the drawn mail: {e:#}");
                    return;
                }
            };
            let pic = crate::picviewer::ViewerPic {
                name: "picture-1.png".into(),
                source: crate::picviewer::PicSource::Bytes(Arc::new(png)),
            };
            let _ = this.update_in(cx, |s, window, cx| s.open_viewer(vec![pic], 0, window, cx));
        })
        .detach();
    }

    pub fn copy_mail_picture(&mut self, image: Arc<Image>, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
        self.notice = Some(tr!("Picture copied").into());
        cx.notify();
    }

    /// Ask where, start in the download folder like the attachments.
    pub fn save_mail_picture(&mut self, image: Arc<Image>, cx: &mut Context<Self>) {
        let dir = self.download_dir();
        let name = format!("picture.{}", extension(image.format));
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let bytes = image.bytes.clone();
            let to = path.clone();
            let written = cx
                .background_executor()
                .spawn(async move {
                    std::fs::write(&to, bytes)?;
                    // from a mail: marked as from the internet on windows
                    mail::attachments::mark_from_internet(&to);
                    Ok::<(), std::io::Error>(())
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match written {
                    Ok(()) => tr!("Saved to {path}", path = path.display()),
                    Err(e) => tr!("Could not save the picture: {e}", e = e),
                });
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_under_the_mouse() {
        let l = |x: f32, y: f32, url: &str| session::LinkBox { x, y, w: 50., h: 10., url: url.into() };
        let links = [l(10., 10., "https://a.example"), l(40., 10., "https://b.example")];
        assert_eq!(link_at(&links, 15., 15.).as_deref(), Some("https://a.example"));
        // overlap: the later one is on top
        assert_eq!(link_at(&links, 45., 15.).as_deref(), Some("https://b.example"));
        assert_eq!(link_at(&links, 5., 15.), None);
        assert_eq!(link_at(&links, 15., 20.), None);
        assert_eq!(link_at(&links, f32::NAN, 15.), None);
    }

    fn pic(x: f32, y: f32, picture: usize) -> Item {
        Item::Image {
            x,
            y,
            w: 10.,
            h: 10.,
            picture,
        }
    }

    #[test]
    fn finds_the_picture_under_the_mouse() {
        let items = vec![pic(0., 0., 0), pic(5., 5., 1), pic(100., 0., 2)];
        assert_eq!(picture_at(&items, 2., 2.), Some(0));
        // overlap: the one drawn last is on top
        assert_eq!(picture_at(&items, 7., 7.), Some(1));
        assert_eq!(picture_at(&items, 105., 5.), Some(2));
        assert_eq!(picture_at(&items, 50., 50.), None);
        assert_eq!(picture_at(&[], 1., 1.), None);
    }

    #[test]
    fn the_row_skips_tiny_pictures_but_not_the_clicked_one() {
        let big = |y: f32, picture: usize| Item::Image { x: 0., y, w: 40., h: 30., picture };
        let tiny = Item::Image { x: 0., y: 0., w: 1., h: 1., picture: 3 };
        let items = vec![big(0., 2), tiny, big(50., 0), big(90., 2)];
        assert_eq!(viewer_order(&items, 0), (vec![2, 0], 1));
        assert_eq!(viewer_order(&items, 3), (vec![2, 3, 0], 1));
        // not on the page at all: first
        assert_eq!(viewer_order(&items, 9), (vec![9, 2, 0], 0));
    }

    fn pb(x: f32, y: f32, w: f32, h: f32) -> session::PictureBox {
        session::PictureBox { x, y, w, h }
    }

    #[test]
    fn a_browser_picture_is_found_where_the_browser_drew_it() {
        let boxes = [pb(0., 0., 100., 100.), pb(10., 10., 20., 20.)];
        // the top one wins
        assert_eq!(box_at(&boxes, 15., 15.), Some(boxes[1]));
        assert_eq!(box_at(&boxes, 50., 50.), Some(boxes[0]));
        assert_eq!(box_at(&boxes, 150., 50.), None);
    }

    #[test]
    fn the_side_layout_picture_is_matched_by_size_not_place() {
        let items = vec![
            Item::Image { x: 0., y: 900., w: 300., h: 120., picture: 4 },
            Item::Image { x: 0., y: 50., w: 40., h: 40., picture: 1 },
        ];
        // the side layout put it 500 px lower than the browser, still the same picture
        assert_eq!(same_picture(&items, &pb(10., 400., 301., 119.)), Some(4));
        // no picture of that size: nothing, the cut out is used then
        assert_eq!(same_picture(&items, &pb(10., 400., 200., 120.)), None);
    }

    fn page_png(w: u32, h: u32) -> Vec<u8> {
        // each pixel says where it is: red = x, green = y
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 0, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn a_picture_is_cut_out_of_the_drawn_mail() {
        // drawn at scale 2: 100 css px wide is a png of 200
        let png = page_png(200, 120);
        let cut = cut_out(&png, 100, &pb(10., 20., 5., 4.)).unwrap();
        let img = image::load_from_memory(&cut).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (10, 8));
        assert_eq!(img.get_pixel(0, 0).0, [20, 40, 0, 255]);
        assert_eq!(img.get_pixel(9, 7).0, [29, 47, 0, 255]);
    }

    #[test]
    fn a_bad_box_or_page_gives_an_error_not_a_crash() {
        let png = page_png(200, 120);
        // outside the page
        assert!(cut_out(&png, 100, &pb(500., 500., 5., 5.)).is_err());
        // past the bottom: cut at the page end
        let cut = cut_out(&png, 100, &pb(0., 50., 10., 100.)).unwrap();
        let img = image::load_from_memory(&cut).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (20, 20));
        assert!(cut_out(b"no png", 100, &pb(0., 0., 5., 5.)).is_err());
        assert!(cut_out(&png, 0, &pb(0., 0., 5., 5.)).is_err());
        assert!(cut_out(&png, 100, &pb(f32::NAN, 0., 5., 5.)).is_err());
    }
}
