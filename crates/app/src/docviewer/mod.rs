// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Preview of a PDF or plain text attachment over the window, in the style of the
//! picture viewer. PDF pages are drawn in a worker process (docpreview), only the
//! ones in view, one at a time, and the textures of far pages go back to the gpu.

mod pages;
mod view;

use lang::tr;
pub(crate) use view::mono_font;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use docpreview::{Failure, Kind, Worker, limits};
use gpui::{AppContext as _, Context, FocusHandle, RenderImage, WeakEntity, Window};
use mail::attachments::AttachmentInfo;

use crate::state::Shell;

/// pages drawn more then this far from the view give their texture back
const KEEP_AROUND: usize = 2;

pub(crate) enum Content {
    Loading,
    Failed(String),
    Pdf(Box<PdfView>),
    Text(docpreview::text::TextPreview),
}

pub(crate) struct PdfView {
    worker: Option<Arc<Worker>>,
    sizes: Vec<(f32, f32)>,
    total: usize,
    /// page -> (px per point it was drawn at, texture)
    tex: HashMap<usize, (f32, Arc<RenderImage>)>,
    bad_pages: HashSet<usize>,
    busy: bool,
    /// the renderer gave up (too slow): the pages drawn so far stay
    stopped: Option<String>,
}

pub(crate) struct DocViewer {
    name: String,
    mid: String,
    info: AttachmentInfo,
    /// of the mail, the main window can be in an other one
    account: String,
    bytes: Option<Arc<Vec<u8>>>,
    content: Content,
    /// None: fit the width
    zoom: Option<f32>,
    scroll: gpui::ScrollHandle,
    /// width and height of the page area, set while rendering
    view: Rc<Cell<(f32, f32)>>,
    scale_factor: f32,
    focus: FocusHandle,
    shell: WeakEntity<Shell>,
    stale: Vec<Arc<RenderImage>>,
    pub(crate) closed: bool,
}

impl DocViewer {
    fn new(mid: String, info: AttachmentInfo, account: String, shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = me.update(cx, |v, cx| v.load(cx));
        });
        Self {
            name: info.name.clone(),
            mid,
            info,
            account,
            bytes: None,
            content: Content::Loading,
            zoom: None,
            scroll: gpui::ScrollHandle::new(),
            view: Rc::new(Cell::new((800., 600.))),
            scale_factor: 1.,
            focus: cx.focus_handle(),
            shell,
            stale: Vec::new(),
            closed: false,
        }
    }

    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn kind(&self) -> Option<Kind> {
        docpreview::kind_of(&self.info.name, &self.info.content_type)
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        // the size the server gave is checked before anything is fetched
        if let Some(why) = too_big(self.kind(), self.info.size) {
            self.content = Content::Failed(why.to_string());
            return;
        }
        let Some(shell) = self.shell.upgrade() else { return };
        let me = cx.entity().downgrade();
        let (mid, info) = (self.mid.clone(), self.info.clone());
        let account = self.account.clone();
        shell.update(cx, |s, cx| {
            s.attachment_bytes(&account, mid, info, cx, move |r, cx| {
                let _ = me.update(cx, |v, cx| match r {
                    Ok(b) => v.got_bytes(Arc::new(b), cx),
                    Err(e) => {
                        v.content = Content::Failed(e);
                        cx.notify();
                    }
                });
            });
        });
    }

    fn got_bytes(&mut self, bytes: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        // the server can say a wrong size: the bytes count
        if let Some(why) = too_big(self.kind(), bytes.len() as u64) {
            self.content = Content::Failed(why.to_string());
            cx.notify();
            return;
        }
        self.bytes = Some(bytes.clone());
        match self.kind() {
            Some(Kind::Text) => {
                self.content = match docpreview::text::preview(&bytes) {
                    Ok(t) => Content::Text(t),
                    Err(e) => Content::Failed(e.to_string()),
                };
                cx.notify();
            }
            Some(Kind::Pdf) => self.open_pdf(bytes, cx),
            Some(Kind::Document) => self.open_document(bytes, cx),
            None => self.content = Content::Failed(tr!("This file can't be shown here").into()),
        }
    }

    /// a docx or odt: the text, unpacked on a background thread (a big one takes a while)
    fn open_document(&mut self, bytes: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        let job = cx.background_executor().spawn(async move { docpreview::office::preview(&bytes) });
        cx.spawn(async move |this, cx| {
            let got = job.await;
            this.update(cx, |v, cx| {
                v.content = match got {
                    Ok(t) => Content::Text(t),
                    Err(e) => Content::Failed(e.to_string()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_pdf(&mut self, bytes: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        // a worker process of its own: a hostile file can only take that one down
        let job = cx.background_executor().spawn(async move {
            let cmd = docpreview::worker_command().map_err(|_| Failure::Gone)?;
            Worker::open(cmd, bytes.to_vec(), limits::OPEN_WAIT)
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.content = match r {
                    Ok(w) => Content::Pdf(Box::new(PdfView {
                        sizes: w.info.pages.clone(),
                        total: w.info.total,
                        worker: Some(Arc::new(w)),
                        tex: HashMap::new(),
                        bad_pages: HashSet::new(),
                        busy: false,
                        stopped: None,
                    })),
                    Err(e) => Content::Failed(e.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// the zoom now, px per point
    pub(crate) fn zoom_now(&self) -> f32 {
        match (&self.content, self.zoom) {
            (_, Some(z)) => z,
            (Content::Pdf(p), None) => {
                let widest = p.sizes.iter().map(|s| s.0).fold(0., f32::max);
                pages::fit_width(widest, self.view.get().0)
            }
            _ => 1.,
        }
    }

    fn page_heights(&self) -> Vec<f32> {
        let z = self.zoom_now();
        match &self.content {
            Content::Pdf(p) => p.sizes.iter().map(|s| s.1 * z).collect(),
            _ => Vec::new(),
        }
    }

    fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    /// pages in view (and the one after), the first one without a sharp texture
    fn next_page_to_draw(&self) -> Option<usize> {
        let Content::Pdf(p) = &self.content else { return None };
        if p.busy || p.worker.is_none() {
            return None;
        }
        let want = self.zoom_now() * self.scale_factor;
        let range = pages::visible(&self.page_heights(), self.scrolled(), self.view.get().1);
        let end = (range.end + 1).min(p.sizes.len());
        (range.start..end).find(|i| {
            !p.bad_pages.contains(i) && !p.tex.get(i).is_some_and(|(s, _)| pages::sharp_enough(*s, want))
        })
    }

    /// Start drawing the next page that is needed, if none runs.
    pub(crate) fn draw_more(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.next_page_to_draw() else { return };
        let Content::Pdf(p) = &mut self.content else { return };
        let Some(worker) = p.worker.clone() else { return };
        p.busy = true;
        let scale = self.zoom_now() * self.scale_factor;
        let job = cx.background_executor().spawn(async move {
            let b = worker.render(page, scale, limits::PAGE_WAIT)?;
            Ok::<_, Failure>(texture(b))
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.page_drawn(page, scale, r);
                cx.notify();
            });
        })
        .detach();
    }

    fn page_drawn(&mut self, page: usize, scale: f32, r: Result<Option<Arc<RenderImage>>, Failure>) {
        let range = pages::visible(&self.page_heights(), self.scrolled(), self.view.get().1);
        let Content::Pdf(p) = &mut self.content else { return };
        p.busy = false;
        match r {
            Ok(Some(tex)) => {
                if let Some((_, old)) = p.tex.insert(page, (scale, tex)) {
                    self.stale.push(old);
                }
            }
            Ok(None) => {
                p.bad_pages.insert(page);
            }
            Err(e @ (Failure::TooSlow | Failure::Gone)) => {
                // the worker process is killed already, dropping it ends it for good
                p.worker = None;
                p.stopped = Some(e.to_string());
            }
            Err(_) => {
                p.bad_pages.insert(page);
            }
        }
        let keep = range.start.saturating_sub(KEEP_AROUND)..range.end + KEEP_AROUND;
        let far: Vec<usize> = p.tex.keys().copied().filter(|i| !keep.contains(i)).collect();
        for i in far {
            if let Some((_, t)) = p.tex.remove(&i) {
                self.stale.push(t);
            }
        }
    }

    fn set_zoom(&mut self, z: Option<f32>, cx: &mut Context<Self>) {
        self.zoom = z.map(|z| z.clamp(pages::MIN_ZOOM, pages::MAX_ZOOM));
        cx.notify();
    }

    pub(crate) fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(Some(pages::zoom_in(self.zoom_now())), cx);
    }

    pub(crate) fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(Some(pages::zoom_out(self.zoom_now())), cx);
    }

    pub(crate) fn fit(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(None, cx);
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Content::Pdf(p) = &mut self.content {
            self.stale.extend(p.tex.drain().map(|(_, (_, t))| t));
            p.worker = None;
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

    pub(crate) fn open_with_program(&mut self, cx: &mut Context<Self>) {
        let (mid, info) = (self.mid.clone(), self.info.clone());
        let _ = self.shell.update(cx, |s, cx| s.open_attachment_of(&self.account, mid, info, cx));
    }

    pub(crate) fn save_as(&mut self, cx: &mut Context<Self>) {
        let (mid, info, bytes) = (self.mid.clone(), self.info.clone(), self.bytes.clone());
        let _ = self.shell.update(cx, |s, cx| match bytes {
            Some(b) => s.save_bytes_as(info.name.clone(), b.to_vec(), cx),
            None => s.save_attachment_as(&self.account, mid, info, cx),
        });
    }
}

/// Too big for a preview, by the size the server gave or the bytes that came.
fn too_big(kind: Option<Kind>, size: u64) -> Option<Failure> {
    let n = usize::try_from(size).unwrap_or(usize::MAX);
    match kind {
        Some(Kind::Pdf) if n > limits::MAX_PDF_BYTES => Some(Failure::TooBig(n)),
        Some(Kind::Text) if n > limits::MAX_TEXT_FILE => Some(Failure::TextTooBig(n)),
        // a zip packs well, the pdf limit is plenty for a document
        Some(Kind::Document) if n > limits::MAX_PDF_BYTES => Some(Failure::TooBig(n)),
        _ => None,
    }
}

/// gpui wants BGRA; the page has a white back so the alpha is full already
fn texture(b: docpreview::Bitmap) -> Option<Arc<RenderImage>> {
    let mut img = image::RgbaImage::from_raw(b.width, b.height, b.rgba)?;
    for px in img.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(img)])))
}

/// a bigger file is only saved or opened, the preview worker would choke on it
const MAX_PREVIEW_BYTES: u64 = 50 * 1024 * 1024;

/// Can this attachment get a preview here.
pub(crate) fn can_preview(a: &AttachmentInfo) -> bool {
    crate::att_actions::has_bytes(a)
        && a.size <= MAX_PREVIEW_BYTES
        && docpreview::kind_of(&a.name, &a.content_type).is_some()
}

impl DocViewer {
    /// A new preview entity, for any window.
    pub(crate) fn open<T: 'static>(mid: String, info: AttachmentInfo, account: String, shell: WeakEntity<Shell>, cx: &mut Context<T>) -> gpui::Entity<Self> {
        cx.new(|cx| DocViewer::new(mid, info, account, shell, cx))
    }
}

impl Shell {
    pub(crate) fn open_doc_viewer(&mut self, mid: String, info: AttachmentInfo, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let account = self.active_id.clone();
        let v = cx.new(|cx| DocViewer::new(mid, info, account, me, cx));
        let f = v.read(cx).focus_handle().clone();
        window.defer(cx, move |window, cx| window.focus(&f, cx));
        self.doc_viewer = Some(v);
        cx.notify();
    }

    /// --demo-open: the preview at once
    pub(crate) fn open_doc_viewer_demo(&mut self, mid: String, info: AttachmentInfo, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let account = self.active_id.clone();
        self.doc_viewer = Some(cx.new(|cx| DocViewer::new(mid, info, account, me, cx)));
    }

    pub(crate) fn doc_viewer_layer(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        layer(&mut self.doc_viewer, cx)
    }
}

/// the preview as the top layer of a window, a closed one is dropped here
pub(crate) fn layer(slot: &mut Option<gpui::Entity<DocViewer>>, cx: &gpui::App) -> Option<gpui::AnyElement> {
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
    fn sizes_are_checked_for_both_kinds() {
        let mb = 1024 * 1024;
        assert_eq!(too_big(Some(Kind::Text), 15 * mb), None);
        assert_eq!(
            too_big(Some(Kind::Text), 17 * mb),
            Some(Failure::TextTooBig(17 * mb as usize))
        );
        assert_eq!(too_big(Some(Kind::Pdf), 17 * mb), None);
        assert!(too_big(Some(Kind::Pdf), 51 * mb).is_some());
        assert_eq!(too_big(None, u64::MAX), None);
    }
}
