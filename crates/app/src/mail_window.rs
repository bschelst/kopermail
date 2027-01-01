// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail in its own window, opened with a double click like in outlook. The window has
//! its own copy of the mail, so selecting another one in the main window changes nothing.

mod find;
mod more;
mod page;
mod open;

mod pics;

use lang::tr;
use std::sync::{Arc, Mutex};

use gpui::{
    AppContext as _, Bounds, Context, Entity, FontWeight, Image, ImageFormat, IntoElement,
    ParentElement, Render, SharedString, Styled, WeakEntity, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, size,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::attachments::AttachmentInfo;
use mail::{ComposeKind, MoveTarget};
use outlook_core::{MessageBody, MessageSummary};
use session::{RenderOptions, RenderedMail, SessionHandle};
use store::Store;
use tokio::runtime::Runtime;

use crate::mail_view::{SharedRenderer, draw, width_for};
use crate::ribbon;
use crate::state::Shell;
use crate::theme::{self, Palette};

/// a smaller change of the width than this is not worth a new drawing
const RESIZE_STEP: u32 = 24;
/// px_8 left and right of the content
const CONTENT_PAD: f32 = 64.;

/// how long a link warning stands before a click on the same link opens it
const WARN_READ: std::time::Duration = std::time::Duration::from_millis(600);

pub struct MailWindow {
    pub(crate) msg: MessageSummary,
    /// the account of the mail, not always the one open in the main window
    account: String,
    /// the server could not confirm the sender. Kept here, the main window forgets it when
    /// an other account opens
    sender_failed: bool,
    body: Option<MessageBody>,
    drawn: Option<(Arc<Image>, RenderedMail)>,
    attachments: Vec<AttachmentInfo>,
    error: Option<String>,
    remote: bool,
    width: std::rc::Rc<std::cell::Cell<f32>>,
    /// made-up mails, the body comes from the demo data
    demo: bool,
    /// the width the mail was last drawn for, 0: not yet
    drawn_width: u32,
    /// a draw again after a resize, waits for the resizing to stop
    _redraw: Option<gpui::Task<()>>,
    pub(crate) shell: WeakEntity<Shell>,
    handle: Option<SessionHandle>,
    rt: Arc<Runtime>,
    renderer: SharedRenderer,
    browser: Option<std::path::PathBuf>,
    load_remote: bool,
    /// the subject, what the taskbar shows. Not while the app is locked
    title: SharedString,
    title_hidden: bool,
    /// tracker protection: no spy pixels in this window either
    no_trackers: bool,
    /// drawn with dark colours, as the main window did when this one opened
    dark: bool,
    /// a link whose text says an other site: (its url, the warning). A second click on
    /// the same link opens it, this window has no ask dialog of its own
    link_warned: Option<(String, String, std::time::Instant)>,
    scale: f32,
    time_fmt: settings::TimeFormat,
    _watch: Option<gpui::Subscription>,
    /// text selection on the drawn mail, like in the reading pane
    sel: Sel,
    focus: Option<gpui::FocusHandle>,
    /// all of To and Cc shown, not one line each
    people_open: bool,
    /// how many names fit on a To/Cc line, measured each paint
    people_fit: crate::views::people_fit::FitCell,
    /// every attachment shown, not only the first ones
    files_open: bool,
    /// the picture viewer and where the pictures of the mail are
    pics: pics::Pics,
    /// an .eml: its pictures in the text as (cid, data url), from the file not a server
    eml_inline: Vec<(String, String)>,
    /// find in this mail (Ctrl+F)
    find: find::WinFind,
    /// the mail drawn as plain text, the html left out
    text_only: bool,
    /// the translation of this mail (DeepL or LibreTranslate)
    mt: more::WinMt,
    /// a mail that can not change here (.eml, .pst, archive, outbox): no read, flag,
    /// forward or rule in the ... menu
    read_only: bool,
    /// a draw that comes back after a newer one started is dropped
    draw_round: u64,
    /// the translation of the selected text, in a card at the mouse
    sel_mt: Option<crate::sel_translate::SelMt>,
}

#[derive(Default)]
struct Sel {
    pts: Option<(gpui::Point<gpui::Pixels>, gpui::Point<gpui::Pixels>)>,
    fixed: Option<(crate::views::selection::Spot, crate::views::selection::Spot)>,
    cell: std::rc::Rc<
        std::cell::Cell<Option<(crate::views::selection::Spot, crate::views::selection::Spot)>>,
    >,
    start: Option<gpui::Point<gpui::Pixels>>,
    dragged: bool,
    /// 2 is a double click (a word), 3 a triple click (the line)
    clicks: usize,
    /// the scroll of the mail and the scroll along while a drag is out of it
    scroll: gpui::ScrollHandle,
    auto: crate::views::drag_scroll::AutoScroll,
}

impl MailWindow {
    fn load(&mut self, store: Arc<Mutex<Store>>, cx: &mut Context<Self>) {
        let kept = mail::offline::cached_list(&store, &self.msg.id);
        let cached = store
            .lock()
            .ok()
            .and_then(|s| s.body(&self.msg.id).ok().flatten());
        if let Some(b) = cached {
            self.body = Some(b);
            self.draw(cx);
        } else if let Some(h) = self.handle.clone() {
            let id = self.msg.id.clone();
            let task = self
                .rt
                .spawn(async move { mail::fetch_body(&h.click(), &id).await });
            cx.spawn(async move |this, cx| {
                let r = task.await;
                let _ = this.update(cx, |w, cx| {
                    match r {
                        Ok(Ok(b)) => {
                            if let Ok(mut s) = store.lock() {
                                let _ = s.put_body(&b);
                            }
                            w.body = Some(b);
                            w.draw(cx);
                        }
                        Ok(Err(e)) => w.error = Some(format!("{e:#}")),
                        Err(e) => w.error = Some(e.to_string()),
                    }
                    cx.notify();
                });
            })
            .detach();
        } else if self.demo {
            self.body = Some(crate::demo::body_for(&self.msg));
            self.draw(cx);
        } else {
            self.error = Some(tr!("Not signed in and not in the cache").into());
        }
        if let Some(list) = kept {
            self.attachments = list.into_iter().filter(|a| !a.inline).collect();
        } else if self.msg.has_attachments
            && let Some(h) = self.handle.clone()
        {
            let id = self.msg.id.clone();
            let task = self
                .rt
                .spawn(async move { mail::attachments::list(&h, &id).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(list)) = task.await {
                    let _ = this.update(cx, |w, cx| {
                        w.attachments = list.into_iter().filter(|a| !a.inline).collect();
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }

    /// The subject is not in the taskbar while the app is locked.
    fn sync_title(&mut self, window: &mut Window, cx: &gpui::App) {
        let locked = crate::lock::is_locked(&self.shell, cx);
        if locked != self.title_hidden {
            self.title_hidden = locked;
            window.set_window_title(if locked { settings::APP_NAME } else { self.title.as_ref() });
        }
    }

    fn mark_drawn_width(&mut self) -> u32 {
        self.drawn_width = width_for(self.width.get());
        self.drawn_width
    }

    /// The window got wider or smaller than the mail was drawn for (or the first draw
    /// came before the window was measured, at 860): draw again once the resizing stops.
    fn redraw_if_resized(&mut self, cx: &mut Context<Self>) {
        if self._redraw.is_some() || self.drawn_width == 0 || self.body.is_none() {
            return;
        }
        if width_for(self.width.get()).abs_diff(self.drawn_width) < RESIZE_STEP {
            return;
        }
        self._redraw = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |w, cx| {
                w._redraw = None;
                if width_for(w.width.get()).abs_diff(w.drawn_width) >= RESIZE_STEP {
                    w.draw(cx);
                }
            });
        }));
    }

    fn draw(&mut self, cx: &mut Context<Self>) {
        let Some(body) = self.body.clone() else {
            return;
        };
        let body = crate::mail_view::tracker_free(body, self.no_trackers).0;
        let allow = self.remote || self.load_remote;
        let opts = RenderOptions {
            width: self.mark_drawn_width(),
            scale: self.scale,
            allow_remote: allow,
            dark: self.dark,
            dark_bg: crate::mail_view::dark_bg(),
        };
        let (cell, browser, handle) = (
            self.renderer.clone(),
            self.browser.clone(),
            // an .eml is on no server, its pictures are in eml_inline
            self.handle.clone().filter(|_| !crate::eml_open::is_eml(&self.msg.id)),
        );
        let eml_inline = self.eml_inline.clone();
        let text_only = self.text_only;
        self.draw_round = self.draw_round.wrapping_add(1);
        let round = self.draw_round;
        let task = self.rt.spawn(async move {
            // Show as plain text: the html stays out, the text of the mail is drawn
            let html = body.html.as_deref().filter(|_| !text_only);
            let mut inline = eml_inline;
            if let (Some(h), Some(api)) = (html, handle.as_ref())
                && h.to_ascii_lowercase().contains("cid:")
            {
                let list = mail::attachments::list(api, &body.id)
                    .await
                    .unwrap_or_default();
                inline = mail::attachments::inline_images(api, &body.id, &list).await;
            }
            let page = mail::format::for_render(html, &body.text, &inline);
            (page.clone(), draw(cell, browser, page, opts).await)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |w, cx| {
                // plain text clicked twice fast: only the last drawing counts
                if w.draw_round != round {
                    return;
                }
                match r {
                    Ok((page, Ok(m))) => {
                        let img = Arc::new(Image::from_bytes(ImageFormat::Png, m.png.clone()));
                        // the window closed: out of gpui too
                        crate::image_release::watch(&img);
                        w.drawn = Some((img, m));
                        // a card of the old drawing would be about text that moved
                        w.sel_mt = None;
                        w.lay_out_pictures(page, cx);
                    }
                    Ok((_, Err(e))) => w.error = Some(format!("{e:#}")),
                    Err(e) => w.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Print or Save as PDF of the mail of this window, with the pictures as it shows them.
    fn print(&mut self, pdf: bool, cx: &mut Context<Self>) {
        let Some(b) = self.body.clone() else {
            return;
        };
        let (m, allow) = (self.msg.clone(), self.remote || self.load_remote);
        let _ = self.shell.update(cx, |s, cx| {
            if pdf {
                s.save_message_pdf(m, b, allow, cx);
            } else {
                s.print_message(m, b, allow, cx);
            }
            cx.notify();
        });
    }

    fn act(
        &self,
        id: &'static str,
        icon: IconName,
        label: &'static str,
        cx: &mut Context<Self>,
        f: fn(&mut Shell, String, gpui::AnyWindowHandle, &mut Context<Shell>),
        close: bool,
    ) -> gpui::AnyElement {
        let mid = self.msg.id.clone();
        // a mail from an .eml file is on no server: reply, move, delete have nothing to work on
        if crate::eml_open::is_eml(&mid) {
            use gpui_kit::component::Disableable as _;
            return ribbon::button(id, icon, label).disabled(true).into_any_element();
        }
        ribbon::button(id, icon, label)
            .on_click(cx.listener(move |w, _, window, cx| {
                let mid = mid.clone();
                let account = w.account.clone();
                let reader = window.window_handle();
                let done = w.shell.update(cx, |s, cx| {
                    let ok = s.back_to_account(&account, cx);
                    if ok {
                        f(s, mid, reader, cx);
                    }
                    cx.notify();
                    ok
                });
                if close && matches!(done, Ok(true)) {
                    window.remove_window();
                }
            }))
            .into_any_element()
    }

    /// The selected text of the mail, none when nothing is selected.
    fn selected_text(&self) -> Option<String> {
        let (_, m) = self.drawn.as_ref()?;
        let (a, b) = self.sel.cell.get().or(self.sel.fixed)?;
        let text = crate::views::selection::text_of(
            &m.text,
            &crate::views::selection::ranges(&m.text, a, b),
        );
        (!text.trim().is_empty()).then_some(text)
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some((_, m)) = &self.drawn else {
            return;
        };
        self.sel.pts = None;
        self.sel.fixed = crate::views::selection::all(&m.text);
        self.sel.dragged = true;
        cx.notify();
    }
}

/// attachments of the mail window before its Show all button
const W_FILES_FIRST: usize = 6;

impl MailWindow {
    /// Ask the teams dots of these addresses at the shell, after this draw.
    fn ask_dots(&self, addrs: Vec<String>, cx: &mut Context<Self>) {
        if addrs.is_empty() {
            return;
        }
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.want_dots(&addrs, cx));
        });
    }

    /// To and Cc like the reader: one line each with "+N more", or all of them in a box
    /// that scrolls. 200 people were a wall over the whole window before.
    fn people(&self, b: &outlook_core::MessageBody, p: &crate::theme::Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let open = self.people_open;
        let lines: Vec<crate::views::people_fit::PeopleLine> = [(tr!("To"), &b.to), (tr!("Cc"), &b.cc)]
            .into_iter()
            .filter_map(|(label, list)| crate::views::people_fit::PeopleLine::new(label, list))
            .collect();
        if lines.is_empty() {
            return div().into_any_element();
        }
        // the teams dots before the names, from the shell like in the reading pane
        let lines: Vec<_> = match self.shell.upgrade() {
            Some(sh) => {
                let s = sh.read(cx);
                lines.into_iter().map(|l| l.with_dots(|a| s.dot_rgb(a))).collect()
            }
            None => lines,
        };
        self.ask_dots(
            lines
                .iter()
                .flat_map(|l| l.addrs.iter().take(crate::presence_dots::MAX_PER_LINE).cloned())
                .collect(),
            cx,
        );
        let toggle = Button::new("w-people")
            .icon(if open { IconName::ChevronUp } else { IconName::ChevronDown })
            .xsmall()
            .ghost()
            .tooltip(if open { tr!("Show less") } else { tr!("Show all recipients") })
            .on_click(cx.listener(|w, _, _, cx| {
                w.people_open = !w.people_open;
                cx.notify();
            }));
        let list = crate::views::people_fit::people_lines(
            "w-people-line",
            &lines,
            open,
            &self.people_fit,
            p,
            toggle.into_any_element(),
            |w: &mut Self, _| w.people_open = true,
            &crate::views::people_fit::Hover {
                place: crate::views::sender::hover_place("w", &self.msg.id),
                mail: self.msg.id.clone(),
            },
            cx,
        );
        h_flex()
            .gap_1()
            .items_start()
            .text_sm()
            .text_color(p.muted)
            .child(div().flex_1().min_w_0().child(list))
            .into_any_element()
    }
}

impl crate::views::drag_scroll::DragView for MailWindow {
    fn dragging(&self) -> bool {
        self.sel.start.is_some()
    }
    fn auto(&self) -> crate::views::drag_scroll::AutoScroll {
        self.sel.auto.clone()
    }
    fn scroll(&self) -> gpui::ScrollHandle {
        self.sel.scroll.clone()
    }
    fn drag_to(&mut self, at: gpui::Point<gpui::Pixels>, moved: f32, _: &mut Context<Self>) {
        if let Some(s) = self.sel.start.as_mut() {
            s.y -= px(moved);
            self.sel.dragged = true;
            self.sel.pts = Some((*s, at));
        }
    }
    fn drag_end(&mut self, cx: &mut Context<Self>) {
        self.sel.start = None;
        self.sel.fixed = if self.sel.dragged { self.sel.cell.get() } else { None };
        self.sel.pts = None;
        cx.notify();
    }
}

impl Render for MailWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_title(window, cx);
        if self.title_hidden {
            return crate::lock::locked_window(&crate::theme::palette(cx));
        }
        // timed from the key or click to the frame that shows it
        gpui::div()
            .size_full()
            .relative()
            .capture_any_mouse_down(|_, _, _| crate::perf::mark("click"))
            .child(self.render_main(window, cx))
            .children(self.viewer_layer(cx))
            .children(self.doc_layer(cx))
            .child(crate::perf::probe())
            .into_any_element()
    }
}
