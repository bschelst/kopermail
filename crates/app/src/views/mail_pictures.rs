// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Right click on a picture in a drawn mail: view, copy or save it. A double click
//! shows it in the viewer. Only the native drawn mail knows where its pictures are,
//! the one big picture of the old engine not.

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

/// a picture shown smaller than this is a spacer or a counter, not in the row
const TINY: f32 = 12.;

/// Where the pictures are on the page (x, y, w, h), kept inside the page of `w` by
/// `h`, tiny ones left out: they get the hand cursor.
pub fn picture_boxes(items: &[Item], w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::Image { x, y, w: iw, h: ih, .. } if *iw >= TINY && *ih >= TINY => {
                let (x0, y0) = (x.clamp(0., w), y.clamp(0., h));
                let (x1, y1) = ((x + iw).clamp(0., w), (y + ih).clamp(0., h));
                (x1 - x0 >= 1. && y1 - y0 >= 1.).then_some((x0, y0, x1 - x0, y1 - y0))
            }
            _ => None,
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
        let (d, width) = (d.clone(), d.asked);
        self.rt.spawn_blocking(move || match htmldraw::layout(&page, width) {
            Ok(p) => {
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
        let (Some(n), Some(origin)) = (d.picture_map(), self.find.page_origin.get()) else {
            return false;
        };
        let at = pos - origin;
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        if skip_links && on_link(&d.mail.links, x, y) {
            return false;
        }
        let Some(i) = picture_at(&n.items, x, y) else {
            return false;
        };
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

    pub fn copy_mail_picture(&mut self, image: Arc<Image>, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
        self.notice = Some("Picture copied".into());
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
                .spawn(async move { std::fs::write(&to, bytes) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match written {
                    Ok(()) => format!("Saved to {}", path.display()),
                    Err(e) => format!("Could not save the picture: {e}"),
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
}
