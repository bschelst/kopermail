// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail in its own window, opened with a double click like in outlook. The window has
//! its own copy of the mail, so selecting another one in the main window changes nothing.

mod pics;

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
    /// tracker protection: no spy pixels in this window either
    no_trackers: bool,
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
                .spawn(async move { mail::fetch_body(&h, &id).await });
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
            self.error = Some("Not signed in and not in the cache".into());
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
        };
        let (cell, browser, handle) = (
            self.renderer.clone(),
            self.browser.clone(),
            // an .eml is on no server, its pictures are in eml_inline
            self.handle.clone().filter(|_| !crate::eml_open::is_eml(&self.msg.id)),
        );
        let eml_inline = self.eml_inline.clone();
        let task = self.rt.spawn(async move {
            let html = body.html.as_deref();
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
                match r {
                    Ok((page, Ok(m))) => {
                        let img = Arc::new(Image::from_bytes(ImageFormat::Png, m.png.clone()));
                        // the window closed: out of gpui too
                        crate::image_release::watch(&img);
                        w.drawn = Some((img, m));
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
        f: fn(&mut Shell, String, &mut Context<Shell>),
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
                let _ = w.shell.update(cx, |s, cx| {
                    f(s, mid, cx);
                    cx.notify();
                });
                if close {
                    window.remove_window();
                }
            }))
            .into_any_element()
    }

    fn page(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some((img, m)) = &self.drawn else {
            return match &self.body {
                // the text until the picture is there: wrapped to the window, never wider
                Some(b) => div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(SharedString::from(b.text.clone()))
                    .into_any_element(),
                None => crate::ui::busy("Loading the message...", p).into_any_element(),
            };
        };
        let (w, h) = (m.width as f32, m.height as f32);
        let mut page = div()
            .relative()
            .overflow_hidden()
            .w(px(w))
            .h(px(h))
            .flex_none()
            .bg(gpui::white())
            .border_1()
            .border_color(p.border)
            .child(gpui::img(img.clone()).size_full())
            .child({
                let o = self.pics.origin.clone();
                gpui::canvas(move |b, _, _| o.set(Some(b.origin)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
            })
            .child(crate::views::selection::layer(
                std::sync::Arc::new(m.text.clone()),
                self.sel.pts,
                self.sel.fixed,
                self.sel.cell.clone(),
                self.sel.clicks,
            ));
        // the hand over the pictures, before the links so these stay on top
        page = page.children(self.picture_hands(w, h));
        for (i, l) in m.links.iter().enumerate() {
            let (x0, y0) = (l.x.clamp(0., w), l.y.clamp(0., h));
            let (x1, y1) = ((l.x + l.w).clamp(0., w), (l.y + l.h).clamp(0., h));
            if x1 - x0 < 1. || y1 - y0 < 1. {
                continue;
            }
            let url = l.url.clone();
            // the hover says where it really goes, a click opens it as it came
            let tip = SharedString::from(crate::views::link_unwrap::unwrap(&url).0);
            page = page.child(
                div()
                    .id(("win-link", i))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .absolute()
                    .left(px(x0))
                    .top(px(y0))
                    .w(px(x1 - x0))
                    .h(px(y1 - y0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |w, _, _, cx| {
                        // the end of a text selection is no click on the link
                        if w.sel.dragged {
                            return;
                        }
                        let u = url.clone();
                        let html = w.body.as_ref().and_then(|b| b.html.clone());
                        let warn = w
                            .shell
                            .upgrade()
                            .and_then(|s| s.read(cx).link_mismatch(&u, html.as_deref()));
                        let same = w.link_warned.as_ref().filter(|(l, _, _)| *l == u);
                        // the second click of a double click is too fast to have read it
                        if same.is_some_and(|(_, _, at)| at.elapsed() < WARN_READ) {
                            return;
                        }
                        let again = same.is_some();
                        if let (Some((shown, real)), false) = (warn, again) {
                            let text = format!(
                                "This link says {shown} but opens {real}. Click it again to open it anyway."
                            );
                            w.link_warned = Some((u, text, std::time::Instant::now()));
                            cx.notify();
                            return;
                        }
                        w.link_warned = None;
                        let _ = w.shell.update(cx, |s, cx| s.open_link(&u, cx));
                        cx.notify();
                    })),
            );
        }
        let this = cx.entity().downgrade();
        let page = page
            .id("win-picture")
            .cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|w, ev: &gpui::MouseDownEvent, window, cx| {
                    // a click on a picture shows it big, a link over it wins
                    if ev.click_count == 1 && w.picture_click(ev.position, window, cx) {
                        return;
                    }
                    // shift+click extends the last selection
                    let start = w.sel.auto.press(&w.sel.scroll, ev.position, ev.modifiers.shift);
                    (w.sel.pts, w.sel.fixed, w.sel.start) = (Some((start, ev.position)), None, Some(start));
                    w.sel.clicks = ev.click_count;
                    w.sel.dragged = ev.click_count >= 2 || start != ev.position;
                    if let Some(f) = &w.focus {
                        window.focus(f, cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|w, ev: &gpui::MouseMoveEvent, _, cx| {
                let Some(start) = w.sel.start else {
                    return;
                };
                if ev.pressed_button != Some(gpui::MouseButton::Left) {
                    w.sel.start = None;
                    return;
                }
                let moved = f32::from((ev.position.x - start.x).abs())
                    + f32::from((ev.position.y - start.y).abs());
                if moved > 4. {
                    w.sel.dragged = true;
                }
                w.sel.pts = Some((start, ev.position));
                cx.notify();
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|w, _, _, cx| {
                    w.sel.start = None;
                    w.sel.fixed = if w.sel.dragged {
                        w.sel.cell.get()
                    } else {
                        None
                    };
                    if !w.sel.dragged {
                        w.sel.cell.set(None);
                    }
                    w.sel.pts = None;
                    cx.notify();
                }),
            )
            .context_menu(move |menu, _, _| {
                let (a, b) = (this.clone(), this.clone());
                menu.item(
                    gpui_kit::component::menu::PopupMenuItem::new("Copy")
                        .icon(IconName::Copy)
                        .on_click(move |_, _, cx| {
                            let _ = a.update(cx, |w, cx| w.copy(cx));
                        }),
                )
                .item(
                    gpui_kit::component::menu::PopupMenuItem::new("Select all").icon(IconName::MousePointerClick).on_click(
                        move |_, _, cx| {
                            let _ = b.update(cx, |w, cx| w.select_all(cx));
                        },
                    ),
                )
            });
        div()
            .id("win-page")
            .w_full()
            // a scroll down must stay down, not slide the mail sideways
            .restrict_scroll_to_axis()
            .overflow_x_scrollbar()
            .child(page)
            .into_any_element()
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some((_, m)) = &self.drawn else {
            return;
        };
        let Some((a, b)) = self.sel.cell.get().or(self.sel.fixed) else {
            return;
        };
        let text = crate::views::selection::text_of(
            &m.text,
            &crate::views::selection::ranges(&m.text, a, b),
        );
        if !text.is_empty() {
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

impl MailWindow {
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        self.scale = window.scale_factor();
        // the room for the mail: the window less the padding of the content (px_8 on both
        // sides). Measured inside the scroll area it only ever got smaller, never wider.
        let room = f32::from(window.viewport_size().width) - CONTENT_PAD;
        if room > 0. {
            self.width.set(room);
        }
        self.redraw_if_resized(cx);
        let m = self.msg.clone();
        let actions = ribbon::strip(&p)
            .child(ribbon::group(
                vec![
                    self.act(
                        "w-reply",
                        IconName::Reply,
                        "Reply",
                        cx,
                        |s, id, cx| s.open_compose_front(ComposeKind::Reply(id), cx),
                        false,
                    ),
                    self.act(
                        "w-reply-all",
                        IconName::ReplyAll,
                        "Reply all",
                        cx,
                        |s, id, cx| s.open_compose_front(ComposeKind::ReplyAll(id), cx),
                        false,
                    ),
                    self.act(
                        "w-forward",
                        IconName::Forward,
                        "Forward",
                        cx,
                        |s, id, cx| s.open_compose_front(ComposeKind::Forward(id), cx),
                        false,
                    ),
                ],
                &p,
            ))
            .child(ribbon::group(
                vec![
                    self.act(
                        "w-delete",
                        IconName::Trash,
                        "Delete",
                        cx,
                        |s, id, cx| s.remove_message_id(id, None, cx),
                        true,
                    ),
                    self.act(
                        "w-archive",
                        IconName::Archive,
                        "Archive",
                        cx,
                        |s, id, cx| s.remove_message_id(id, Some(MoveTarget::Archive), cx),
                        true,
                    ),
                    self.act(
                        "w-junk",
                        IconName::ShieldAlert,
                        "Junk",
                        cx,
                        |s, id, cx| s.remove_message_id(id, Some(MoveTarget::Junk), cx),
                        true,
                    ),
                ],
                &p,
            ))
            .child(ribbon::group(
                vec![
                    ribbon::button("w-print", IconName::Printer, "Print")
                        .on_click(cx.listener(|w, _, _, cx| w.print(false, cx)))
                        .into_any_element(),
                    ribbon::button("w-pdf", IconName::Download, "Save as PDF...")
                        .on_click(cx.listener(|w, _, _, cx| w.print(true, cx)))
                        .into_any_element(),
                ],
                &p,
            ));
        let from = self
            .body
            .as_ref()
            .map(|b| b.from.clone())
            .filter(|f| !f.is_empty())
            .unwrap_or(m.from.clone());
        let header = v_flex()
            .gap_1()
            .pb_3()
            .border_b_1()
            .border_color(p.border)
            // two lines at most like the reading pane, all of it in the tooltip (and
            // the title bar)
            .child(
                div()
                    .id("w-subject")
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .tooltip({
                        let tip = SharedString::from(m.subject.clone());
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        }
                    })
                    // selectable like in the reading pane, the 2 lines are the clamp of
                    // the view self, a clamped div around it can not be selected
                    .child(
                        crate::views::reader::pickable(
                            "w-subject-text",
                            if m.subject.is_empty() { "(no subject)" } else { &m.subject },
                        )
                        .scrollable(false)
                        .max_lines(2),
                    ),
            )
            .child({
                // like the reading pane: the picture, who and when. The actions are in
                // the toolbar above, not a second time here
                let photo = self
                    .shell
                    .upgrade()
                    .and_then(|sh| sh.read(cx).photos.get(&m.from_address));
                let (name, addr) = crate::views::reader::split_name(&from);
                let who = crate::views::sender::Sender {
                    place: "w",
                    mail_id: &m.id,
                    name: &name,
                    addr: &addr,
                    unverified: self.shell.upgrade().is_some_and(|sh| {
                        sh.read(cx).invites.get(&m.id).is_some_and(|x| {
                            matches!(x.sender, mail::extras::SenderCheck::Failed { .. })
                        })
                    }),
                    shell: self.shell.clone(),
                };
                // like outlook: date right on the name line, To and Cc under the
                // first letter of the name, not under the picture
                let date = div()
                    .flex_none()
                    .text_sm()
                    .text_color(p.muted)
                    .child(crate::views::full_date(m.received, self.time_fmt));
                let name_row = h_flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(who.line(&p, true, cx)))
                    .child(date);
                let people = self.body.as_ref().map(|b| self.people(b, &p, cx));
                v_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child({
                                // the teams status in the corner, like the reading pane
                                let face = crate::views::avatar::avatar(&m.from, photo, 40., self.scale);
                                let rgb = self.shell.upgrade().and_then(|sh| sh.read(cx).dot_rgb(&addr));
                                self.ask_dots(vec![addr.clone()], cx);
                                crate::presence_dots::with_dot(face, rgb, p.surface)
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(name_row)
                                    .children(people),
                            ),
                    )
                    .children(crate::hover_card::layer(&who.hover_place(), &m.id, |a, cx| {
                        self.shell.upgrade().map(|s| crate::hover_card::known_of(s.read(cx), a)).unwrap_or_default()
                    }, self.shell.clone(), self.scale, &p, cx))
            });
        let files = self.file_cards(&p, cx);
        let blocked = !self.remote
            && !self.load_remote
            && self
                .body
                .as_ref()
                .and_then(|b| b.html.as_deref())
                .is_some_and(session::wants_remote);
        let width_cell = self.width.clone();
        // the width of the window, not of the mail in it: else the measured width never
        // changed on a resize (and a wide mail scrolls sideways in `win-page`)
        let mut content = v_flex()
            .w_full()
            .gap_3()
            .px_8()
            .py_5()
            .child(
                gpui::canvas(
                    move |b, _, _| {
                        // only a smaller room than the window (a scrollbar) counts here
                        let now = f32::from(b.size.width);
                        if now > 0. && now < width_cell.get() {
                            width_cell.set(now);
                        }
                    },
                    |_, _, _, _| {},
                )
                .w_full()
                .h(px(0.)),
            )
            .child(header)
            .child(files)
            .when(blocked, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .items_center()
                        .text_sm()
                        .child(div().flex_1().min_w(crate::theme::spx(160.)).text_color(p.muted).child(
                            "Pictures from the internet are blocked to protect your privacy.",
                        ))
                        .child(
                            Button::new("w-pictures")
                                .label("Show pictures")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|w, _, _, cx| {
                                    w.remote = true;
                                    w.draw(cx);
                                })),
                        ),
                )
            })
            .when_some(self.link_warned.as_ref(), |d, (_, text, _)| {
                d.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .text_color(p.danger)
                        .child(IconName::TriangleAlert)
                        .child(SharedString::from(text.clone())),
                )
            })
            .child(self.page(&p, cx));
        if let Some(e) = &self.error {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(p.danger)
                    .child(SharedString::from(e.clone())),
            );
        }
        v_flex()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            // the focus is on the whole window, so the keys below work everywhere in it
            .when_some(self.focus.clone(), |d, f| d.track_focus(&f))
            // ctrl+p prints the mail of this window, not the one of the main window.
            // ctrl+c copies the selection, ctrl+a takes all text of the mail
            .on_key_down(cx.listener(|w, ev: &gpui::KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                if k.modifiers.secondary() && !k.modifiers.shift && !k.modifiers.alt {
                    match k.key.as_str() {
                        "p" => w.print(false, cx),
                        "c" => w.copy(cx),
                        "a" => w.select_all(cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    return;
                }
                // PgUp, PgDn, Home and End scroll the mail of this window, it had none
                let m = &k.modifiers;
                let plain = !(m.control || m.alt || m.shift || m.platform);
                if plain && crate::views::find::page_scroll(&w.sel.scroll, k.key.as_str(), cx) {
                    cx.stop_propagation();
                }
            }))
            .child(self.title_strip(&p, window, cx))
            .child(
                div()
                    .bg(p.surface)
                    .border_b_1()
                    .border_color(p.border)
                    .child(actions),
            )
            .child(
                div()
                    .id("win-scroll")
                    .flex_1()
                    .min_h_0()
                    .child(content)
                    .child(crate::views::drag_scroll::follower(self, cx))
                    // first the scrollbar, then track: the other way the handle got the
                    // content and not the view, so PgUp/PgDn did not move (max was 0)
                    .overflow_y_scrollbar()
                    .track_scroll(&self.sel.scroll),
            )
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
        let lines: Vec<crate::views::people_fit::PeopleLine> = [("To", &b.to), ("Cc", &b.cc)]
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
            .tooltip(if open { "Show less" } else { "Show all recipients" })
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

impl Shell {
    /// Double click in the list: the mail in its own window.
    pub fn open_mail_window(&mut self, id: String, cx: &mut Context<Self>) {
        let msg = self
            .visible_messages()
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .or_else(|| {
                self.store
                    .lock()
                    .ok()
                    .and_then(|s| s.message(&id).ok().flatten())
            });
        let Some(msg) = msg else { return };
        if msg.is_draft {
            return self.open_draft(id, cx);
        }
        self.show_mail_window(msg, None, cx);
    }

    /// The window for one mail. `preset` is a mail that is not on a server (an .eml
    /// file): its body and files are given, nothing is fetched.
    pub(crate) fn show_mail_window(
        &mut self,
        msg: MessageSummary,
        preset: Option<crate::eml_open::Preset>,
        cx: &mut Context<Self>,
    ) {
        let title: SharedString = if msg.subject.is_empty() {
            "(no subject)".into()
        } else {
            msg.subject.clone().into()
        };
        let store = self.store.clone();
        let w = MailWindow {
            msg,
            body: None,
            drawn: None,
            attachments: Vec::new(),
            error: None,
            remote: false,
            width: std::rc::Rc::new(std::cell::Cell::new(860.)),
            demo: self.demo,
            drawn_width: 0,
            _redraw: None,
            shell: cx.entity().downgrade(),
            handle: self.handle.clone(),
            rt: self.rt.clone(),
            renderer: self.renderer.clone(),
            browser: self.settings.general.browser.clone(),
            load_remote: self.settings.mail.load_remote_images,
            no_trackers: self.settings.privacy.block_trackers,
            link_warned: None,
            scale: self.scale,
            time_fmt: self.settings.regional.time_format,
            _watch: None,
            sel: Sel::default(),
            focus: None,
            people_open: false,
            people_fit: Default::default(),
            files_open: false,
            pics: Default::default(),
            eml_inline: Vec::new(),
        };
        let bounds = Bounds::centered(None, size(px(980.), px(820.)), cx);
        // our own title bar like the main window and the compose window
        let options = crate::chrome::window_options(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some(settings::APP_NAME.into()),
                ..Default::default()
            },
            title,
            self.settings.appearance.system_title_bar,
        );
        // after this update: the new window draws at once and reads the shell (the
        // photos), inside the click on the list that is a double lease and a crash
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                // focused from the start, else PgUp/PgDn and ctrl+c went nowhere until
                // a click in the mail
                let handle = cx.focus_handle();
                window.focus(&handle, cx);
                let e: Entity<MailWindow> = cx.new(|cx| {
                    let mut w = w;
                    w.focus = Some(handle);
                    match preset {
                        Some(pre) => {
                            w.attachments = pre.files.into_iter().filter(|a| !a.inline).collect();
                            w.body = Some(pre.body);
                            w.eml_inline = pre.inline;
                            // the bytes of the .eml stay as long as this window is open
                            let id = w.msg.id.clone();
                            cx.on_release(move |w: &mut MailWindow, cx| {
                                let _ = w.shell.update(cx, |s, _| s.emls.retain(|(i, _)| *i != id));
                            })
                            .detach();
                            w.draw(cx);
                        }
                        None => w.load(store, cx),
                    }
                    // the main window state changes (a saved file), this window shows it
                    if let Some(shell) = w.shell.upgrade() {
                        w._watch = Some(cx.observe(&shell, |_, _, cx| cx.notify()));
                    }
                    w
                });
                e
            });
            if let Err(e) = opened {
                let _ = me.update(cx, |s, cx| {
                    s.notice = Some(format!("Cannot open the mail window: {e}"));
                    cx.notify();
                });
            }
        });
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
        if crate::lock::is_locked(&self.shell, cx) {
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
