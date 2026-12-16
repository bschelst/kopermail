// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading pane: header with recipients and categories, attachments to save, the body as
//! rich text (html) or plain text, the rest of the conversation, agent proposals.

use chrono::{DateTime, Local};
use gpui::{Context, Div, FontWeight, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::ComposeKind;
use settings::{DateStyle, TimeFormat};

use crate::state::Shell;
use crate::theme::Palette;

/// the logo in the empty reading pane
const EMPTY_LOGO: f32 = 96.;

pub(crate) fn full_date(unix: i64, fmt: TimeFormat) -> String {
    let Some(t) = DateTime::from_timestamp(unix, 0).filter(|_| unix != 0) else {
        return String::new();
    };
    let t = t.with_timezone(&Local);
    match fmt {
        TimeFormat::H24 => t.format("%A %-d %B %Y, %H:%M").to_string(),
        TimeFormat::H12 => t.format("%A %-d %B %Y, %-I:%M %p").to_string(),
    }
}

/// "Ann Smith <ann@x.com>" to ("Ann Smith", "ann@x.com"), a bare address to ("", it).
pub(crate) fn split_name(s: &str) -> (String, String) {
    let s = s.trim();
    match (s.rfind('<'), s.ends_with('>')) {
        (Some(i), true) => (
            s[..i].trim().trim_matches('"').to_owned(),
            s[i + 1..s.len() - 1].to_owned(),
        ),
        _ if s.contains('@') => (String::new(), s.to_owned()),
        _ => (s.to_owned(), String::new()),
    }
}

/// "Fri 27 Nov 2026 19:41" (or "Fri 27/11/2026 19:41"), shorter than the full date.
pub(crate) fn short_full_date(unix: i64, fmt: TimeFormat, style: DateStyle) -> String {
    let Some(t) = DateTime::from_timestamp(unix, 0).filter(|_| unix != 0) else {
        return String::new();
    };
    let t = t.with_timezone(&Local);
    let day = format!("{} {}", t.format("%a"), t.format(style.pattern()));
    let time = match fmt {
        TimeFormat::H24 => t.format("%H:%M"),
        TimeFormat::H12 => t.format("%-I:%M %p"),
    };
    format!("{day} {time}")
}

/// Bytes at the start that every preview shares (cut at a word), when that is a real
/// piece like a "CAUTION: this message originated externally" banner. 0 when not.
fn shared_lead(previews: &[String]) -> usize {
    const MIN: usize = 24;
    let Some((first, rest)) = previews.split_first() else {
        return 0;
    };
    if rest.is_empty() {
        return 0;
    }
    let mut len = first.len();
    for p in rest {
        len = len.min(
            first
                .char_indices()
                .zip(p.chars())
                .find(|((_, a), b)| a != b)
                .map_or(first.len().min(p.len()), |((i, _), _)| i),
        );
    }
    // back to a word edge, so no half word stays in front
    let cut = first[..len].rfind(' ').map_or(0, |i| i + 1);
    let full_word = len == first.len() || first[len..].starts_with(' ');
    let cut = if full_word { len } else { cut };
    // every mail must keep some own text, else the lead is all there is
    if cut < MIN || previews.iter().any(|p| p[cut..].trim().is_empty()) {
        return 0;
    }
    cut
}

/// header text the user can select and copy, same as the subject
pub(crate) fn pickable(id: impl Into<gpui::ElementId>, text: &str) -> gpui_kit::component::text::TextView {
    gpui_kit::component::text::TextView::markdown(id, crate::people::view::md_escape(text))
        .selectable(true)
}

/// bytes of text shown while the drawing of the mail is not there yet
const TEXT_FIRST_CAP: usize = 30_000;
/// bytes of text in the plain view of a very long mail
const TEXT_ONLY_CAP: usize = 400_000;

/// attachments shown before the Show all button
const ATT_FIRST: usize = 6;

/// a subject longer than this gets a tooltip with all of it
const SUBJECT_TIP_FROM: usize = 60;


fn size_label(bytes: u64) -> String {
    match bytes {
        b if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
        b => format!("{} KB", b.div_ceil(1024).max(1)),
    }
}

/// Outlook preset colors, preset0 is red and so on. Unknown ones get the accent.
pub(crate) fn category_color(
    name: &str,
    cats: &[mail::mailbox::Category],
    p: &Palette,
) -> gpui::Hsla {
    let preset = cats
        .iter()
        .find(|c| c.name == name)
        .and_then(|c| c.color.strip_prefix("preset"))
        .and_then(|n| n.parse::<u32>().ok());
    match preset {
        Some(n) => {
            const HUES: [f32; 10] = [0., 25., 40., 55., 120., 170., 210., 260., 300., 340.];
            gpui::hsla(HUES[n as usize % HUES.len()] / 360., 0.6, 0.5, 1.)
        }
        None => p.accent,
    }
}

impl Shell {
    /// The mail as outlook draws it, or the text view while drawing or when asked.
    fn message_body(
        &self,
        m: &outlook_core::MessageSummary,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let view = &self.mail_view;
        // measure the pane each paint, a resize draws the mail again at the new width
        let width_cell = self.reader_width.clone();
        let (pane_cell, inset_cell) = (self.reader_pane_w.clone(), self.reader_inset.clone());
        let mut col = v_flex().gap_2().w_full().child(
            gpui::canvas(
                move |bounds, _, _| {
                    let w = f32::from(bounds.size.width);
                    width_cell.set(w);
                    // what the pane takes off, so a mail drawn ahead gets this width too
                    let pane = pane_cell.get();
                    if pane > w {
                        inset_cell.set(pane - w);
                    }
                },
                |_, _, _, _| {},
            )
            .w_full()
            .h(gpui::px(0.))
            // a measure only, it may not push the rest down with a gap of its own
            .mb(gpui::px(-8.)),
        );
        if view.needs_redraw(self.reader_width.get()) {
            let allow = view.key.as_ref().is_some_and(|k| k.1);
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, |s, cx| {
                    s.render_mail(allow, cx);
                    cx.notify();
                });
            });
        }
        // wraps in a narrow pane, the buttons ran out of view at the right before
        let mut bar = h_flex().gap_2().items_center().flex_wrap().min_w_0().text_sm();
        // not for junk or a flagged sender, there a trust click is a trap
        let can_trust = self.selected().is_some_and(|m| {
            !m.from_address.is_empty()
                && !self.in_junk(&m.id)
                && !self
                    .invites
                    .get(&m.id)
                    .is_some_and(|x| matches!(x.sender, mail::extras::SenderCheck::Failed { .. }))
        });
        if view.blocked && !view.text_only {
            bar = bar
                .px_3()
                .py_1()
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .child(div().text_color(p.muted).child(IconName::Info))
                .child(
                    div()
                        .flex_1()
                        // 200 was wider then a narrow card, the text ran over its edge
                        .min_w(gpui::px(120.))
                        .text_color(p.muted)
                        .child("Pictures from the internet are blocked to protect your privacy."),
                )
                // the two buttons stay together, at 1100 px the second one went alone
                // to a line of its own. Narrow they go under the text as one group
                .child(self.picture_buttons(can_trust, cx));
        }
        // "Show as plain text" is in the "..." of the header, here only the way back
        if view.text_only {
            bar = bar.child(div().flex_1()).child(
                Button::new("text-view")
                    .label("Formatted view")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mail_view.text_only = false;
                        cx.notify();
                    })),
            );
        }
        // a empty bar gave a gap of air above the mail
        if view.blocked || view.text_only {
            col = col.child(bar);
        }
        // a translation (DeepL / LibreTranslate) takes the place of the mail
        if let Some((t, instead)) = self.translated_block(p, cx) {
            if instead {
                return col.child(t).into_any_element();
            }
            col = col.child(t);
        }
        if view.trackers.count > 0 && !view.text_only {
            col = col.child(self.trackers_line(&view.trackers, p));
        }

        let drawn = view.current().filter(|_| !view.text_only).cloned();
        if let Some(d) = drawn {
            self.lay_out_side(&d);
            let (w, h) = (d.mail.width as f32, d.mail.height as f32);
            let mut page = div()
                .relative()
                .overflow_hidden()
                .w(gpui::px(w))
                .h(gpui::px(h))
                .flex_none()
                // no frame of its own, the card around the mail is the only border
                .bg(gpui::white());
            page = match &d.native {
                Some(n) => page.children(super::native_page::elements(n, w, h)),
                None => page.child(gpui::img(d.image.clone()).size_full()),
            };
            // The selection is worked out while the picture is drawn, with where it is
            // at that moment: a place kept from an earlier frame was stale after a scroll
            // and every press landed on the first letter. The mouse only keeps its window
            // points, the canvas turns them into text and paints the light behind it.
            page = page.child(super::selection::layer(
                d.texts.clone(),
                self.mail_pts,
                self.mail_sel,
                self.mail_sel_cell.clone(),
                self.mail_clicks,
            ));
            // a hand over a picture says a click opens it. Only the cursor: no
            // listeners, the press still goes to the page for the selection. Before the
            // links, so a picture in a link keeps the link on top
            if !self.mail_view.text_only {
                page = page.children(d.hand_boxes(w, h).into_iter().map(
                    |(x, y, bw, bh)| {
                        div()
                            .absolute()
                            .left(gpui::px(x))
                            .top(gpui::px(y))
                            .w(gpui::px(bw))
                            .h(gpui::px(bh))
                            .cursor(gpui::CursorStyle::PointingHand)
                    },
                ));
            }
            for (i, l) in d.mail.links.iter().enumerate() {
                // a link box never reaches outside the mail picture, so a mail can not
                // lay a click area over the buttons of the app
                let (x0, y0) = (l.x.clamp(0., w), l.y.clamp(0., h));
                let (x1, y1) = ((l.x + l.w).clamp(0., w), (l.y + l.h).clamp(0., h));
                if x1 - x0 < 1. || y1 - y0 < 1. {
                    continue;
                }
                let url = l.url.clone();
                let hover_url = l.url.clone();
                page = page.child(
                    div()
                        .id(("mail-link", i))
                        .absolute()
                        .left(gpui::px(x0))
                        .top(gpui::px(y0))
                        .w(gpui::px(x1 - x0))
                        .h(gpui::px(y1 - y0))
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            let next = over.then(|| hover_url.clone());
                            if this.hover_link != next {
                                this.hover_link = next;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // the end of a text selection is no click on the link
                            if this.mail_dragged {
                                return;
                            }
                            this.open_mail_link(&url, cx);
                            cx.notify();
                        })),
                );
            }
            // the hits of find over the picture, and where the picture is in the window
            // so find can scroll to a hit
            let origin = self.find.page_origin.clone();
            page = page.children(self.find_overlay(cx)).child(
                gpui::canvas(move |b, _, _| origin.set(Some(b.origin)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            );
            let this = cx.entity().downgrade();
            let menu_origin = self.find.page_origin.clone();
            let menu_drawn = d.clone();
            let page = page
                .id("mail-picture")
                .cursor(gpui::CursorStyle::IBeam)
                // ctrl and the wheel: bigger or smaller, like in outlook
                .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, window, cx| {
                    if !ev.modifiers.secondary() {
                        return;
                    }
                    cx.stop_propagation();
                    let y = f32::from(ev.delta.pixel_delta(gpui::px(16.)).y);
                    if y.abs() > 0.5 {
                        this.step_mail_zoom(y > 0., window, cx);
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                        // a click on a picture shows it big, a link over it wins
                        if ev.click_count == 1 && this.picture_click(ev.position, window, cx) {
                            return;
                        }
                        // shift+click: from the start of the last selection to here
                        let start = super::drag_scroll::DragView::auto(this).press(&this.find.scroll, ev.position, ev.modifiers.shift);
                        this.mail_pts = Some((start, ev.position));
                        (this.keys_on_list, this.mail_sel) = (false, None);
                        this.mail_drag = Some(start);
                        // a double click is a selection too, kept on mouse up
                        this.mail_clicks = ev.click_count;
                        this.mail_dragged = ev.click_count >= 2 || start != ev.position;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                    let Some(start) = this.mail_drag else {
                        return;
                    };
                    if ev.pressed_button != Some(gpui::MouseButton::Left) {
                        this.mail_drag = None;
                        return;
                    }
                    let moved = f32::from((ev.position.x - start.x).abs())
                        + f32::from((ev.position.y - start.y).abs());
                    if moved > 4. {
                        this.mail_dragged = true;
                    }
                    this.mail_pts = Some((start, ev.position));
                    cx.notify();
                }))
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.mail_drag = None;
                        // a plain click is no selection; a drag is fixed on the text, so
                        // a scroll afterwards does not move it
                        if this.mail_dragged {
                            this.mail_sel = this.mail_sel_cell.get();
                        } else {
                            this.mail_sel = None;
                            this.mail_sel_cell.set(None);
                        }
                        this.mail_pts = None;
                        cx.notify();
                    }),
                )
                .context_menu(move |menu, window, cx| {
                    let (a, b) = (this.clone(), this.clone());
                    // a picture under the mouse (native drawn mails only) gets its own items
                    let picture = menu_origin.get().and_then(|origin| {
                        let at = window.mouse_position() - origin;
                        menu_drawn.picture_under(f32::from(at.x), f32::from(at.y))
                    });
                    let menu = match picture {
                        Some(img) => {
                            let (c, s, o) = (this.clone(), this.clone(), this.clone());
                            let img2 = img.clone();
                            let at = window.mouse_position();
                            menu.item(
                                gpui_kit::component::menu::PopupMenuItem::new("View picture")
                                    .icon(IconName::Maximize)
                                    .on_click(move |_, window, cx| {
                                        let _ = o.update(cx, |sh, cx| sh.show_picture_at(at, false, window, cx));
                                    }),
                            )
                            .item(
                                gpui_kit::component::menu::PopupMenuItem::new("Copy picture")
                                    .icon(IconName::Copy)
                                    .on_click(move |_, _, cx| {
                                        let img = img.clone();
                                        let _ =
                                            c.update(cx, |sh, cx| sh.copy_mail_picture(img, cx));
                                    }),
                            )
                            .item(
                                gpui_kit::component::menu::PopupMenuItem::new("Save picture as...")
                                    .icon(IconName::Save)
                                    .on_click(move |_, _, cx| {
                                        let img = img2.clone();
                                        let _ =
                                            s.update(cx, |sh, cx| sh.save_mail_picture(img, cx));
                                    }),
                            )
                            .separator()
                        }
                        None => super::link_unwrap::link_items(menu, this.upgrade().and_then(|e| e.read(cx).hover_link.clone())),
                    };
                    menu.item(
                        gpui_kit::component::menu::PopupMenuItem::new("Copy")
                            .icon(IconName::Copy)
                            .on_click(move |_, _, cx| {
                                let _ = a.update(cx, |s, cx| s.copy_mail_text(cx));
                            }),
                    )
                    .item(
                        gpui_kit::component::menu::PopupMenuItem::new("Select all").icon(IconName::MousePointerClick).on_click(
                            move |_, _, cx| {
                                let _ = b.update(cx, |s, cx| s.select_all_mail_text(cx));
                            },
                        ),
                    )
                });
            // a mail wider than the pane scrolls sideways, each mail opens at its left
            // edge. The bar for it is at the bottom of the pane, see reader_body
            {
                let mut seen = self.mail_x_key.borrow_mut();
                if seen.as_deref() != Some(d.key.0.as_str()) {
                    self.mail_x.set_offset(gpui::Point::default());
                    *seen = Some(d.key.0.clone());
                }
            }
            col = col.child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        div()
                            .id("mail-page")
                            .w_full()
                            .overflow_x_scroll()
                            // else a wheel or touchpad down went sideways too, the mail
                            // slid to the left while you scrolled down
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.mail_x)
                            .child(page),
                    ),
            );
            if view.quote != crate::mail_view::Quote::None {
                let folded = view.quote == crate::mail_view::Quote::Folded;
                col = col.child(
                    h_flex().pt_1().child(
                        Button::new("quote-fold")
                            .icon(IconName::Ellipsis)
                            .outline()
                            .xsmall()
                            .tooltip(if folded { "Show the old mail" } else { "Hide the old mail" })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_quote(cx))),
                    ),
                );
            }
            if d.mail.cut {
                col = col.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(p.muted)
                        .child("Very long mail, only the first part is shown.")
                        .child(
                            Button::new("show-rest-text")
                                .label("Show all as plain text")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mail_view.text_only = true;
                                    cx.notify();
                                })),
                        ),
                );
            }
            return col.into_any_element();
        }

        if view.busy && !view.text_only {
            col = col.child(crate::ui::busy("Opening the mail...", p));
        }
        if let Some(e) = &view.error {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(p.danger)
                    .child(format!("Could not draw the mail as HTML: {e}")),
            );
        }
        let has_rich =
            self.body.as_ref().is_some_and(|b| b.html.is_some()) && !self.rich.is_empty();
        // while the drawing comes only the start of the text, the plain view more
        let waiting = view.busy && !view.text_only;
        let cap = if waiting { TEXT_FIRST_CAP } else { TEXT_ONLY_CAP };
        let (rich, rich_cut) = first_lines(&self.rich, cap);
        // while the drawing comes a table of the text version was a box of lines
        let cleaned;
        let rich = if waiting {
            cleaned = super::boxtext::rich_without_table_lines(rich);
            &cleaned[..]
        } else {
            rich
        };
        let plain_cut = !has_rich && self.body.as_ref().is_some_and(|b| b.text.len() > cap);
        // "Show as plain text": a view you can select in and copy from
        let plain_sel = self
            .body
            .as_ref()
            .filter(|b| view.text_only && !b.text.trim().is_empty())
            .map(|b| self.plain_body_text(b, cap));
        let body = if let Some(text) = plain_sel {
            div()
                .line_height(gpui::relative(1.55))
                .child(super::plain_select::plain_view("plain-body", &text))
        } else if has_rich {
            div()
                .line_height(gpui::relative(1.5))
                .child(super::rich::rich_text(
                    rich,
                    p,
                    self.find_query(cx).as_deref(),
                    cx.entity().downgrade(),
                ))
        } else if self.body.is_none() && self.body_loading {
            // the spinner, like the other pages that wait for the server
            crate::ui::busy("Loading the message...", p)
        } else {
            let text: SharedString = match (&self.body, self.body_loading) {
                // still being drawn: a table as text was a box of lines for a moment
                (Some(b), _) if !b.text.trim().is_empty() && waiting => {
                    super::boxtext::without_table_lines(&self.plain_body_text(b, cap)).into()
                }
                (Some(b), _) if !b.text.trim().is_empty() => self.plain_body_text(b, cap),
                (Some(_), _) => "(empty message)".into(),
                (None, true) => "Loading the message...".into(),
                (None, false) => m.preview.clone().into(),
            };
            // find colours its hits in the plain text too
            let hits = self
                .find_query(cx)
                .map(|q| super::find::text_hits(&text, &q))
                .unwrap_or_default();
            let mark = gpui::HighlightStyle {
                background_color: Some(gpui::hsla(0.15, 1., 0.5, 0.4)),
                ..Default::default()
            };
            div().line_height(gpui::relative(1.55)).child(
                gpui::StyledText::new(text).with_highlights(hits.into_iter().map(|r| (r, mark))),
            )
        };
        // the text view goes along with the zoom
        let body = body.text_size(gpui::px(self.settings.appearance.font_size * self.mail_zoom()));
        col.child(body)
            .when(rich_cut || plain_cut, |c| {
                c.child(div().pt_2().text_xs().text_color(p.muted).child(if waiting {
                    "The rest of the mail shows when it is drawn..."
                } else {
                    "Very long mail, the rest is left out here."
                }))
            })
            .into_any_element()
    }

    fn attachment_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut row = h_flex().gap_2().flex_wrap();
        // many files: the first ones and a button for the rest, like outlook. 15 of them
        // took the whole pane and the mail itself was out of view
        let many = self.attachments.len() > ATT_FIRST + 2 && !self.attachments_all;
        let shown = if many { ATT_FIRST } else { self.attachments.len() };
        let shell = cx.entity().downgrade();
        let (mid, list) = (self.selected_message.clone().unwrap_or_default(), std::rc::Rc::new(self.attachments.clone()));
        let (sh, m2, l2) = (shell.clone(), mid.clone(), list.clone());
        let saved = std::rc::Rc::new(crate::att_cards::saved_map(self, &mid, &list));
        let cards = crate::att_cards::Cards {
            place: "r",
            tips: self.doc_viewer.is_none() && self.viewer.is_none(),
            saved,
            mid,
            list,
            shell,
            on_preview: std::rc::Rc::new(move |a, window, cx| {
                let (m, l) = (m2.clone(), l2.clone());
                let _ = sh.update(cx, |s, cx| s.preview_attachment(m, a, &l, window, cx));
            }),
        };
        for i in 0..shown {
            row = row.child(cards.card(i, p));
        }
        if many {
            let total: u64 = self.attachments.iter().map(|a| a.size).sum();
            row = row.child(
                div().flex_none().child(Button::new("att-show-all")
                    .label(format!(
                        "Show all {} attachments ({})",
                        self.attachments.len(),
                        size_label(total)
                    ))
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.attachments_all = true;
                        cx.notify();
                    }))),
            );
        }
        row
    }

    fn thread_list(&self, current: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        let fmt = self.settings.regional.time_format;
        let style = self.settings.regional.date_style;
        let mut list = v_flex()
            .gap_0p5()
            .pt_4()
            .border_t_1()
            .border_color(p.border)
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(p.muted)
                    .child(format!("Conversation \u{b7} {} messages", self.thread.len())),
            );
        let previews: Vec<String> = self
            .thread
            .iter()
            .map(|m| m.preview.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        // the same warning banner on top of every mail says nothing, the new text does
        let cut = shared_lead(&previews);
        // newest on top, like the mail list
        let mut order: Vec<usize> = (0..self.thread.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(self.thread[i].received));
        for i in order {
            let m = &self.thread[i];
            let id = m.id.clone();
            let here = m.id == current;
            let hover = p.raised;
            let preview = previews[i][cut..].trim_start().to_owned();
            list = list.child(
                h_flex()
                    .id(("thread", i))
                    .gap_3()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .when(here, |d| d.bg(p.selected))
                    .when(!here, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_message(id.clone(), cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(gpui::px(160.))
                            .flex_none()
                            .truncate()
                            .when(here, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(SharedString::from(m.from.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(p.muted)
                            .child(SharedString::from(preview)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.muted)
                            .child(short_full_date(m.received, fmt, style)),
                    ),
            );
        }
        list
    }

    /// The open mail, with the AI panel at its right when that is open.
    pub(super) fn reader_pane(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let p = &p.area(::settings::ThemeArea::Reader);
        // the pane measured also without an open mail: the mails drawn ahead need it
        let pane_cell = self.reader_pane_w.clone();
        let body = self.reader_body(p, cx).relative().child(
            gpui::canvas(
                move |b, _, _| pane_cell.set(f32::from(b.size.width)),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        // the AI panel: right, bottom or floating, as set
        let pane = self.with_ai(body, p, cx);
        // the mail tabs over it all, only from two tabs on
        match self.mail_tab_strip(p, cx) {
            Some(strip) => v_flex()
                .size_full()
                .child(strip)
                .child(pane.flex_1().min_h_0()),
            None => pane,
        }
    }

    fn reader_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.selection.len() > 1 {
            let root = v_flex().size_full().bg(p.bg);
            return crate::theme::backdrop(root, ::settings::ThemeArea::Reader, p, cx)
                .items_center()
                .justify_center()
                .text_color(p.muted)
                .child(format!("{} messages selected", self.selection.len()))
                .child(div().text_sm().child(
                    "Delete, Move, Archive, Read, Flag, Pin and Categorize work on all of them",
                ));
        }
        let Some(m) = self.selected().cloned() else {
            // the empty pane: the logo of the app over the hint, a bit faded
            let root = v_flex().size_full().bg(p.bg);
            return crate::theme::backdrop(root, ::settings::ThemeArea::Reader, p, cx)
                .items_center()
                .justify_center()
                .gap_4()
                .text_color(p.muted)
                .child(crate::ui::glowing_logo("empty-logo", EMPTY_LOGO, p.accent, self.logo_glow))
                .child("Select a message to read it");
        };

        // at most two lines, a long subject took the room of the sender before. The
        // whole one in a tooltip, the clamp has no "..." of its own
        let full_subject = m.subject.clone();
        let (subject_state, subject_clamped) = self.subject_state(&m.subject, cx);
        let subject = div()
            .id("mail-subject-box")
            .when(m.subject.chars().count() > SUBJECT_TIP_FROM, |d| {
                d.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(full_subject.clone()).build(window, cx)
                })
            })
            .relative()
            .text_xl()
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(gpui::relative(1.25))
            // selectable like the rest of the mail, as escaped markdown text. The 2 lines
            // are the view's own clamp: a clipped box around it scrolled while dragging a
            // selection, the subject jumped down and the sender and To got selected too
            .child(
                gpui_kit::component::text::TextView::new(&subject_state)
                    .selectable(true)
                    .scrollable(false)
                    .max_lines(2),
            )
            // the clamp cuts without "...", so put one over the end of line 2
            .when(subject_clamped, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .pl_1()
                        .bg(p.bg)
                        .child("…"),
                )
            });
        // like outlook: the subject on top, the sender and the mail in a card under it
        // gap_2: the bars (external sender, pictures) sat with a lot of air between
        let mut content = v_flex()
            .gap_2()
            .p_5()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_lg()
            .shadow_md()
            .child(self.header(&m, p, cx));
        if m.is_draft {
            let id = m.id.clone();
            content = content.child(
                h_flex().gap_2().justify_end().child(
                    Button::new("edit-draft")
                        .icon(IconName::SquarePen)
                        .label("Continue writing")
                        .small()
                        .primary()
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_draft(id.clone(), cx)),
                        ),
                ),
            );
        }
        if let Some(b) = self.pgp_bar(&m.id, p) {
            content = content.child(b);
        }
        if let Some(b) = self.smime_bar(&m.id, p) {
            content = content.child(b);
        }
        if let Some(j) = self.junk_bar(&m.id, p, cx) {
            content = content.child(j);
        }
        if let Some(w) = self.sender_warning(&m.id, p, cx) {
            content = content.child(w);
        }
        // the address field, else the address in "Name <address>"
        let from = if m.from_address.is_empty() { &m.from } else { &m.from_address };
        content = content.children(self.sender_safety_bars(from, p));
        if let Some(card) = self.invite_card(&m.id, p, cx) {
            content = content.child(card);
        }
        if let Some(b) = self.receipt_bar(&m.id, p, cx) {
            content = content.child(b);
        }
        if !self.attachments.is_empty() {
            content = content.child(self.attachment_row(p, cx));
        }

        for d in self.drafts.iter().filter(|d| d.reply_to == m.id) {
            let id = d.id;
            let text = d.body.clone();
            let reply_to = m.id.clone();
            content = content.child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .border_1()
                    .border_color(p.accent)
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("Reply proposed by {}", d.source)),
                    )
                    .child(SharedString::from(d.body.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new(("use-proposal", id as usize))
                                    .label("Use as reply")
                                    .small()
                                    .primary()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let draft = mail::Draft {
                                            // the proposal is plain text, the editor wants html
                                            body: mail::format::text_to_html(&text),
                                            html: true,
                                            ..mail::Draft::default()
                                        };
                                        this.open_compose_with(
                                            ComposeKind::Reply(reply_to.clone()),
                                            Some((draft, None)),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(("discard", id as usize))
                                    .label("Discard")
                                    .small()
                                    .danger().outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.discard_draft(id);
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        content = content.child(self.message_body(&m, p, cx));
        // under the mail, like outlook: answer without going back up
        let answer = |id: &'static str,
                      icon: IconName,
                      label: &'static str,
                      kind: fn(String) -> ComposeKind,
                      cx: &mut Context<Self>| {
            let mid = m.id.clone();
            Button::new(id)
                .icon(icon)
                .label(label)
                .small()
                .outline()
                .on_click(
                    cx.listener(move |this, _, _, cx| this.open_compose(kind(mid.clone()), cx)),
                )
        };
        content = content.child(
            h_flex()
                .gap_2()
                .pt_2()
                .child(answer(
                    "end-reply",
                    IconName::Reply,
                    "Reply",
                    ComposeKind::Reply,
                    cx,
                ))
                .child(answer(
                    "end-reply-all",
                    IconName::ReplyAll,
                    "Reply all",
                    ComposeKind::ReplyAll,
                    cx,
                ))
                .child(answer(
                    "end-forward",
                    IconName::Forward,
                    "Forward",
                    ComposeKind::Forward,
                    cx,
                )),
        );
        let mut page = v_flex()
            .gap_4()
            .px_6()
            .py_5()
            // the whole pane like outlook, the drawn mail follows up to its own 1600
            .max_w(gpui::px(1600.))
            .child(subject)
            .child(content);
        if !self.thread.is_empty() {
            page = page.child(self.thread_list(&m.id, p, cx));
        }

        // the find bar stays above the mail: inside the scroll it went out of view as
        // soon as a hit further down was shown
        let root = v_flex().size_full().bg(p.bg);
        crate::theme::backdrop(root, ::settings::ThemeArea::Reader, p, cx)
            .children(self.find_bar(p, cx).map(|bar| {
                div()
                    .flex_none()
                    .px_5()
                    .pt_3()
                    .border_b_1()
                    .border_color(p.border)
                    .child(bar)
            }))
            .child(
            div()
                .relative()
                .w_full()
                .flex_1()
                .min_h_0()
                .child(
            div()
                .id("reader")
                .size_full()
                // a click anywhere in the mail, also next to the picture or on the
                // subject, gives PgUp/PgDn to the mail and not to the list anymore
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        if this.keys_on_list {
                            this.keys_on_list = false;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }
                    }),
                )
                .child(page).child(super::drag_scroll::follower(self, cx))
                .overflow_y_scrollbar()
                .track_scroll(&self.find.scroll),
                )
                // a wide mail: the sideways bar at the bottom of the pane, always in
                // view. At the end of the mail it was below the screen, nobody saw it
                .when(self.mail_x.max_offset().x > gpui::px(0.5), |d| {
                    d.child(
                        div().absolute().left_0().right(gpui::px(12.)).bottom_0().h(gpui::px(12.)).child(
                            gpui_kit::component::scroll::Scrollbar::horizontal(&self.mail_x)
                                .mode(gpui_kit::component::scroll::ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                    )
                }),
        )
    }
}

/// A file name as the part that may get "..." and the extension that stays in view.
pub(crate) fn split_ext(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.chars().count() <= 8 => {
            (stem.to_owned(), format!(".{ext}"))
        }
        _ => (name.to_owned(), String::new()),
    }
}

impl Shell {
    /// The plain body as shared text, made once per mail and not on every frame (a
    /// mouse move over the reader draws again). At most `cap` bytes, a 5 MB text
    /// laid out as one block froze the window.
    fn plain_body_text(&self, b: &outlook_core::MessageBody, cap: usize) -> SharedString {
        let key = format!("{}#{}#{cap}", b.id, b.text.len());
        let mut cached = self.plain_body.borrow_mut();
        if let Some((k, text)) = cached.as_ref()
            && *k == key
        {
            return text.clone();
        }
        let text = SharedString::from(b.text[..cut_at(&b.text, cap)].to_owned());
        *cached = Some((key, text.clone()));
        text
    }
}

/// A byte place at or before `cap` that is a char boundary.
fn cut_at(text: &str, cap: usize) -> usize {
    if text.len() <= cap {
        return text.len();
    }
    let mut end = cap;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// The first lines of the styled text up to about `cap` bytes, and whether some
/// were left out.
fn first_lines(lines: &[mail::format::RichLine], cap: usize) -> (&[mail::format::RichLine], bool) {
    let mut used = 0usize;
    for (i, l) in lines.iter().enumerate() {
        used += l.iter().map(|s| s.text.len()).sum::<usize>() + 1;
        if used > cap {
            return (&lines[..i.max(1).min(lines.len())], true);
        }
    }
    (lines, false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn thread_previews_lose_the_shared_banner() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let banner = "CAUTION: This message originated externally, please use caution";
        let both = v(&[&format!("{banner} Hi Bart"), &format!("{banner} Thanks, done")]);
        let cut = super::shared_lead(&both);
        assert_eq!(&both[0][cut..], "Hi Bart");
        assert_eq!(&both[1][cut..], "Thanks, done");
        // a short shared start is no banner, half words never get cut
        assert_eq!(super::shared_lead(&v(&["Hello there", "Hello again"])), 0);
        // one mail or all text the same: nothing cut
        assert_eq!(super::shared_lead(&v(&[banner])), 0);
        assert_eq!(super::shared_lead(&v(&[banner, banner])), 0);
        assert_eq!(super::shared_lead(&[]), 0);
        // no panic on letters of more bytes
        let _ = super::shared_lead(&v(&["\u{e9}\u{e9}\u{e9} a", "\u{e9}\u{e8}"]));
    }

    #[test]
    fn the_extension_stays_out_of_the_cut_part() {
        let (s, e) = super::split_ext("Change_request_Azure.docx");
        assert_eq!((s.as_str(), e.as_str()), ("Change_request_Azure", ".docx"));
        assert_eq!(super::split_ext(".bashrc").1, "");
        assert_eq!(super::split_ext("noext").1, "");
        assert_eq!(super::split_ext("a.verylongextension").1, "");
    }

    use super::*;

    #[test]
    fn names_and_addresses() {
        assert_eq!(
            split_name("Ann Smith <ann@x.com>"),
            ("Ann Smith".into(), "ann@x.com".into())
        );
        assert_eq!(
            split_name("\"Gruyaert, E\" <e@x.com>"),
            ("Gruyaert, E".into(), "e@x.com".into())
        );
        assert_eq!(split_name("bob@x.com"), (String::new(), "bob@x.com".into()));
    }

    #[test]
    fn sizes() {
        assert_eq!(size_label(10), "1 KB");
        assert_eq!(size_label(3 * 1024 * 1024), "3.0 MB");
    }
}

#[cfg(test)]
mod date_style_tests {
    use super::short_full_date;
    use settings::{DateStyle, TimeFormat};

    #[test]
    fn short_date_uses_month_names_or_numbers() {
        // noon utc: the same day in every time zone of europe and america
        let t = chrono::NaiveDate::from_ymd_opt(2026, 11, 29)
            .and_then(|d| d.and_hms_opt(12, 0, 0))
            .map(|d| d.and_utc().timestamp())
            .unwrap_or_default();
        let names = short_full_date(t, TimeFormat::H24, DateStyle::Names);
        assert!(names.starts_with("Sun 29 Nov 2026 "), "{names}");
        let nums = short_full_date(t, TimeFormat::H24, DateStyle::Numbers);
        assert!(nums.starts_with("Sun 29/11/2026 "), "{nums}");
        for s in DateStyle::ALL {
            let shown = short_full_date(t, TimeFormat::H24, s);
            assert!(shown.starts_with(&format!("Sun {} ", s.example())), "{shown}");
        }
        assert_eq!(short_full_date(0, TimeFormat::H24, DateStyle::Names), "");
    }
}
