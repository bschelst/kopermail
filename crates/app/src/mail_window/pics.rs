// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The pictures and files of a mail window: the attachment cards, the picture viewer
//! over the window, and a double click on a picture of the mail. The window shows the
//! mail as one picture, so where its pictures are comes from a layout of the same html
//! at the same width, made in the background after each drawing.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, Pixels, Point, Window, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};

use super::{MailWindow, W_FILES_FIRST};
use crate::picviewer::{PicSource, PictureViewer, ViewerPic};
use crate::theme::Palette;

/// the layout of the drawn mail: its items and the pictures as png
struct Laid {
    width: u32,
    items: Vec<htmldraw::Item>,
    pictures: Vec<Arc<Vec<u8>>>,
}

#[derive(Default)]
pub(super) struct Pics {
    pub viewer: Option<Entity<PictureViewer>>,
    /// the preview of a PDF or text file
    pub doc: Option<Entity<crate::docviewer::DocViewer>>,
    /// where the mail page is in the window, set each paint
    pub origin: Rc<Cell<Option<Point<Pixels>>>>,
    laid: Option<Arc<Laid>>,
}

impl MailWindow {
    /// After a drawing: where the pictures are, in the background. Only for a mail
    /// with pictures in it.
    pub(super) fn lay_out_pictures(&mut self, page: String, cx: &mut Context<Self>) {
        self.pics.laid = None;
        if !page.to_ascii_lowercase().contains("<img") {
            return;
        }
        let width = self.drawn_width;
        let task = self.rt.spawn_blocking(move || htmldraw::layout(&page, width));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(p)) = task.await else { return };
            let laid = Laid {
                width,
                items: p.items,
                pictures: p.pictures.into_iter().map(|x| x.png).collect(),
            };
            let _ = this.update(cx, |w, _| {
                if w.drawn_width == width {
                    w.pics.laid = Some(Arc::new(laid));
                }
            });
        })
        .detach();
    }

    /// A hand cursor over each picture of the drawn mail, so its clear a click opens it.
    /// Only the cursor, the press still goes to the page.
    pub(super) fn picture_hands(&self, w: f32, h: f32) -> Vec<gpui::Div> {
        let Some(laid) = self.pics.laid.as_ref().filter(|l| l.width == self.drawn_width) else {
            return Vec::new();
        };
        crate::views::mail_pictures::picture_boxes(&laid.items, w, h)
            .into_iter()
            .map(|(x, y, bw, bh)| {
                div()
                    .absolute()
                    .left(gpui::px(x))
                    .top(gpui::px(y))
                    .w(gpui::px(bw))
                    .h(gpui::px(bh))
                    .cursor(gpui::CursorStyle::PointingHand)
            })
            .collect()
    }

    /// A click on the page: the picture under it in the viewer. False when there is
    /// no picture there or a link is on it (then the press selects text).
    pub(super) fn picture_click(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(laid), Some(origin)) = (self.pics.laid.clone(), self.pics.origin.get()) else {
            return false;
        };

        if laid.width != self.drawn_width {
            return false;
        }
        let at = pos - origin;
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let on_link = self
            .drawn
            .as_ref()
            .is_some_and(|(_, m)| crate::views::mail_pictures::on_link(&m.links, x, y));
        if on_link {
            return false;
        }
        let Some(i) = crate::views::mail_pictures::picture_at(&laid.items, x, y) else {
            return false;
        };
        let (row, ix) = crate::views::mail_pictures::viewer_order(&laid.items, i);
        let pics = row
            .iter()
            .filter_map(|p| laid.pictures.get(*p))
            .enumerate()
            .map(|(k, png)| ViewerPic {
                name: format!("picture-{}.png", k + 1),
                source: PicSource::Bytes(png.clone()),
            })
            .collect();
        self.open_viewer(pics, ix, window, cx);
        true
    }

    pub(super) fn open_viewer(
        &mut self,
        pics: Vec<ViewerPic>,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pics.is_empty() {
            return;
        }
        let (shell, account) = (self.shell.clone(), self.account.clone());
        let v = cx.new(|cx| PictureViewer::new(pics, ix, account, shell, cx));
        let f = v.read(cx).focus_handle().clone();
        // after the mouse down: the page under it takes the focus back on that one
        window.defer(cx, move |window, cx| window.focus(&f, cx));
        self.pics.viewer = Some(v);
        cx.notify();
    }

    /// the viewer over the window, None when closed
    pub(super) fn viewer_layer(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        crate::picviewer::layer(&mut self.pics.viewer, cx)
    }

    /// the PDF or text preview over the window, None when closed
    pub(super) fn doc_layer(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        crate::docviewer::layer(&mut self.pics.doc, cx)
    }

    fn open_doc(&mut self, mid: String, info: mail::attachments::AttachmentInfo, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let v = crate::docviewer::DocViewer::open(mid, info, self.account.clone(), self.shell.clone(), cx);
        let f = v.read(cx).focus_handle().clone();
        window.defer(cx, move |window, cx| window.focus(&f, cx));
        self.pics.doc = Some(v);
        cx.notify();
    }

    /// The attachment cards, the first ones and a button for the rest.
    pub(super) fn file_cards(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut files = h_flex().gap_2().flex_wrap();
        let many = self.attachments.len() > W_FILES_FIRST + 2 && !self.files_open;
        let shown = if many { W_FILES_FIRST } else { self.attachments.len() };
        let mid = self.msg.id.clone();
        let list = Rc::new(self.attachments.clone());
        let me = cx.entity().downgrade();
        let (m2, l2, sh) = (mid.clone(), list.clone(), self.shell.clone());
        let account = self.account.clone();
        let saved = self
            .shell
            .upgrade()
            .map(|s| crate::att_cards::saved_map(s.read(cx), &self.account, &mid, &list))
            .unwrap_or_default();
        let cards = crate::att_cards::Cards {
            place: "w",
            account: self.account.clone(),
            tips: self.pics.doc.is_none(),
            mid,
            list,
            shell: self.shell.clone(),
            saved: Rc::new(saved),
            on_preview: Rc::new(move |a, window, cx| {
                let account = account.clone();
                let (mid, list) = (m2.clone(), l2.clone());
                if crate::att_actions::has_bytes(&a) && crate::picviewer::is_picture_name(&a.name) {
                    let (row, ix) = crate::att_actions::picture_row(&mid, &list, &a.id);
                    let _ = me.update(cx, |w, cx| w.open_viewer(row, ix, window, cx));
                } else if crate::docviewer::can_preview(&a) {
                    let _ = me.update(cx, |w, cx| w.open_doc(mid, a, window, cx));
                } else {
                    let _ = sh.update(cx, |s, cx| {
                        s.open_attachment_of(&account, mid, a, cx);
                    });
                }
            }),
        };
        for i in 0..shown {
            files = files.child(cards.card(i, p));
        }
        if many {
            files = files.child(
                div().h(crate::theme::spx(52.)).flex().items_center().child(
                    Button::new("w-files-all")
                        .label(format!("Show all {} attachments", self.attachments.len()))
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|w, _, _, cx| {
                            w.files_open = true;
                            cx.notify();
                        })),
                ),
            );
        }
        files
    }
}
