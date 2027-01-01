// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The picture viewer, like outlook: a double click on a picture of a mail (or a
//! picture attachment) shows it big over a dark backdrop, with zoom, turn, save and
//! copy. The pictures of the same mail are one row: Left and Right go through them.
//! A picture is decoded once in the background, the texture is capped (decode.rs).

mod decode;
mod math;
mod view;

use lang::tr;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Bounds, Context, FocusHandle, Pixels, RenderImage, WeakEntity, Window};
use mail::attachments::AttachmentInfo;

use crate::state::Shell;

pub(crate) use decode::is_picture_name;

/// Where a picture comes from: bytes we have, or an attachment still to fetch.
#[derive(Clone)]
pub(crate) enum PicSource {
    Bytes(Arc<Vec<u8>>),
    Attachment { mid: String, info: AttachmentInfo },
}

#[derive(Clone)]
pub(crate) struct ViewerPic {
    pub name: String,
    pub source: PicSource,
}

/// the decoded current picture
struct Shown {
    bytes: Arc<Vec<u8>>,
    pixels: Arc<image::RgbaImage>,
    moving: Option<decode::Moving>,
    orig: (u32, u32),
    tex: Option<(u8, Arc<RenderImage>)>,
}

pub(crate) struct PictureViewer {
    pics: Vec<ViewerPic>,
    ix: usize,
    shown: Option<Shown>,
    error: Option<String>,
    /// None: fit to the view (follows a resize)
    zoom: Option<f32>,
    turn: u8,
    pan: (f32, f32),
    /// mouse start and pan at the start of a drag
    drag: Option<(gpui::Point<Pixels>, (f32, f32))>,
    view: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    /// of the mail the pictures are from, the next ones are only fetched when asked for
    account: String,
    shell: WeakEntity<Shell>,
    /// textures that are not shown any more, given back to the gpu at the next frame
    stale: Vec<Arc<RenderImage>>,
    /// a newer load wins over an older one still running
    round: u64,
    pub(crate) closed: bool,
}

impl PictureViewer {
    pub(crate) fn new(
        pics: Vec<ViewerPic>,
        ix: usize,
        account: String,
        shell: WeakEntity<Shell>,
        cx: &mut Context<Self>,
    ) -> Self {
        let v = Self {
            ix: ix.min(pics.len().saturating_sub(1)),
            pics,
            shown: None,
            error: None,
            zoom: None,
            turn: 0,
            pan: (0., 0.),
            drag: None,
            view: Rc::new(Cell::new(Bounds::default())),
            focus: cx.focus_handle(),
            account,
            shell,
            stale: Vec::new(),
            round: 0,
            closed: false,
        };
        // after this update: an attachment asks the main window for its bytes, and
        // that window can be the one that opens the viewer right now
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = me.update(cx, |v, cx| v.load(cx));
        });
        v
    }

    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn name(&self) -> &str {
        self.pics.get(self.ix).map_or("", |p| p.name.as_str())
    }

    /// fetch (when an attachment) and decode the current picture
    fn load(&mut self, cx: &mut Context<Self>) {
        self.round += 1;
        let round = self.round;
        if let Some(old) = self.shown.take().and_then(|s| s.tex) {
            self.stale.push(old.1);
        }
        self.error = None;
        let Some(pic) = self.pics.get(self.ix).cloned() else {
            self.error = Some(tr!("No picture").into());
            return;
        };
        match pic.source {
            PicSource::Bytes(bytes) => self.decode(bytes, round, cx),
            PicSource::Attachment { mid, info } => {
                let me = cx.entity().downgrade();
                let Some(shell) = self.shell.upgrade() else {
                    self.error = Some(tr!("The main window is gone").into());
                    return;
                };
                let ix = self.ix;
                let account = self.account.clone();
                shell.update(cx, |s, cx| {
                    s.attachment_bytes(&account, mid, info, cx, move |r, cx| {
                        let _ = me.update(cx, |v, cx| match r {
                            Ok(b) => {
                                let bytes = Arc::new(b);
                                // next time it is there at once
                                if let Some(p) = v.pics.get_mut(ix) {
                                    p.source = PicSource::Bytes(bytes.clone());
                                }
                                if v.round == round {
                                    v.decode(bytes, round, cx);
                                }
                            }
                            Err(e) => {
                                if v.round == round {
                                    v.error = Some(e);
                                    cx.notify();
                                }
                            }
                        });
                    });
                });
            }
        }
    }

    fn decode(&mut self, bytes: Arc<Vec<u8>>, round: u64, cx: &mut Context<Self>) {
        let turn = self.turn;
        let b = bytes.clone();
        let job = cx.background_executor().spawn(async move {
            let d = decode::decode(&b)?;
            let tex = decode::texture(&d.pixels, d.moving.as_ref(), turn);
            anyhow::Ok((d, tex))
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.round != round {
                    return;
                }
                match r {
                    Ok((d, tex)) => {
                        v.shown = Some(Shown {
                            bytes,
                            pixels: d.pixels,
                            moving: d.moving,
                            orig: d.orig,
                            tex: Some((turn, tex)),
                        });
                    }
                    Err(e) => v.error = Some(tr!("Cannot show this picture: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// a new texture for the turn, from the pixels decoded before
    fn retexture(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.shown.as_ref() else { return };
        let (pixels, moving, turn, round) =
            (s.pixels.clone(), s.moving.clone(), self.turn, self.round);
        let job = cx
            .background_executor()
            .spawn(async move { decode::texture(&pixels, moving.as_ref(), turn) });
        cx.spawn(async move |this, cx| {
            let tex = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.round != round || v.turn != turn {
                    return;
                }
                if let Some(s) = v.shown.as_mut()
                    && let Some(old) = s.tex.replace((turn, tex))
                {
                    v.stale.push(old.1);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// the size of the original, turned
    fn size(&self) -> Option<(f32, f32)> {
        let s = self.shown.as_ref()?;
        Some(math::turned((s.orig.0 as f32, s.orig.1 as f32), self.turn))
    }

    fn view_size(&self) -> (f32, f32) {
        let b = self.view.get();
        (f32::from(b.size.width), f32::from(b.size.height))
    }

    /// the zoom now, the fit one worked out when fitting
    pub(crate) fn zoom_now(&self) -> f32 {
        match (self.zoom, self.size()) {
            (Some(z), _) => z,
            (None, Some(s)) => math::fit_zoom(s, self.view_size()),
            (None, None) => 1.0,
        }
    }

    fn set_zoom(&mut self, z: f32, at: Option<(f32, f32)>, cx: &mut Context<Self>) {
        let old = self.zoom_now();
        let z = math::clamp_zoom(z);
        let at = at.unwrap_or((0., 0.));
        self.pan = math::zoom_around(self.pan, at, old, z);
        self.zoom = Some(z);
        self.keep_in_view();
        cx.notify();
    }

    fn keep_in_view(&mut self) {
        if let Some(s) = self.size() {
            let z = self.zoom_now();
            self.pan = math::clamp_pan(self.pan, (s.0 * z, s.1 * z), self.view_size());
        }
    }

    pub(crate) fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(math::zoom_in(self.zoom_now()), None, cx);
    }

    pub(crate) fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(math::zoom_out(self.zoom_now()), None, cx);
    }

    pub(crate) fn fit(&mut self, cx: &mut Context<Self>) {
        self.zoom = None;
        self.pan = (0., 0.);
        cx.notify();
    }

    pub(crate) fn actual(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(1.0, None, cx);
    }

    pub(crate) fn rotate(&mut self, right: bool, cx: &mut Context<Self>) {
        self.turn = if right { math::turn_right(self.turn) } else { math::turn_left(self.turn) };
        self.pan = (0., 0.);
        self.retexture(cx);
        cx.notify();
    }

    pub(crate) fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.pics.len() as isize;
        if n < 2 {
            return;
        }
        self.ix = (self.ix as isize + by).rem_euclid(n) as usize;
        (self.zoom, self.turn, self.pan) = (None, 0, (0., 0.));
        self.load(cx);
        cx.notify();
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.shown.take().and_then(|s| s.tex) {
            self.stale.push(t.1);
        }
        self.give_back(window);
        self.closed = true;
        cx.notify();
    }

    fn give_back(&mut self, window: &mut Window) {
        for t in self.stale.drain(..) {
            let _ = window.drop_image(t);
        }
    }

    pub(crate) fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.shown.as_ref() else { return };
        let img = match image::guess_format(&s.bytes).ok().and_then(gpui_format) {
            Some(f) => gpui::Image::from_bytes(f, s.bytes.to_vec()),
            None => match decode::png_of(&s.pixels) {
                Some(png) => gpui::Image::from_bytes(gpui::ImageFormat::Png, png),
                None => return,
            },
        };
        let _ = self.shell.update(cx, |sh, cx| sh.copy_mail_picture(Arc::new(img), cx));
    }

    pub(crate) fn save_as(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.shown.as_ref() else { return };
        let bytes = s.bytes.clone();
        let name = file_name_for(self.name(), &bytes);
        let _ = self
            .shell
            .update(cx, |sh, cx| sh.save_bytes_as(name, bytes.to_vec(), cx));
    }
}

fn gpui_format(f: image::ImageFormat) -> Option<gpui::ImageFormat> {
    Some(match f {
        image::ImageFormat::Png => gpui::ImageFormat::Png,
        image::ImageFormat::Jpeg => gpui::ImageFormat::Jpeg,
        image::ImageFormat::Gif => gpui::ImageFormat::Gif,
        image::ImageFormat::WebP => gpui::ImageFormat::Webp,
        image::ImageFormat::Bmp => gpui::ImageFormat::Bmp,
        _ => return None,
    })
}

/// a file name with the right extension: "picture.png" for a picture of the text
fn file_name_for(name: &str, bytes: &[u8]) -> String {
    let ext = image::guess_format(bytes)
        .ok()
        .and_then(|f| f.extensions_str().first().copied())
        .unwrap_or("png");
    let name = name.trim();
    if name.is_empty() {
        return format!("picture.{ext}");
    }
    if name.rsplit_once('.').is_some_and(|(s, _)| !s.is_empty()) {
        name.to_owned()
    } else {
        format!("{name}.{ext}")
    }
}

impl Shell {
    /// Open the viewer over the main window.
    pub(crate) fn open_viewer(
        &mut self,
        pics: Vec<ViewerPic>,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pics.is_empty() {
            return;
        }
        let me = cx.entity().downgrade();
        let account = self.active_id.clone();
        let v = cx.new(|cx| PictureViewer::new(pics, ix, account, me, cx));
        let f = v.read(cx).focus_handle().clone();
        // after the mouse down: the page under it takes the focus back on that one
        window.defer(cx, move |window, cx| window.focus(&f, cx));
        self.viewer = Some(v);
        cx.notify();
    }

    /// --demo-open: the viewer at once, it gets the keys after a click in it
    pub(crate) fn open_viewer_demo(&mut self, pics: Vec<ViewerPic>, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let account = self.active_id.clone();
        self.viewer = Some(cx.new(|cx| PictureViewer::new(pics, 0, account, me, cx)));
    }

    /// The viewer layer, None when it is closed.
    pub(crate) fn viewer_layer(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        layer(&mut self.viewer, cx)
    }
}

/// the viewer of a window as its top layer, a closed one is dropped here
pub(crate) fn layer(
    slot: &mut Option<gpui::Entity<PictureViewer>>,
    cx: &App,
) -> Option<gpui::AnyElement> {
    use gpui::IntoElement as _;
    if slot.as_ref().is_some_and(|v| v.read(cx).closed) {
        *slot = None;
    }
    slot.clone().map(|v| v.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_name_keeps_or_adds_the_extension() {
        let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        assert_eq!(file_name_for("", &png), "picture.png");
        assert_eq!(file_name_for("photo.jpg", &png), "photo.jpg");
        assert_eq!(file_name_for("photo", &png), "photo.png");
        assert_eq!(file_name_for("x", b"junk"), "x.png");
    }
}
