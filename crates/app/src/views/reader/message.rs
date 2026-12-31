// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One mail in the reading pane, with its attachments.

use lang::{tr, trn};
use super::*;

impl Shell {
    /// The mail as outlook draws it, or the text view while drawing or when asked.
    pub(super) fn message_body(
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
                // the two buttons stay together. In front of the text: at the right the
                // assistant card lay over them
                .child(self.picture_buttons(can_trust, cx))
                .child(
                    div()
                        .flex_1()
                        // 200 was wider then a narrow card, the text ran over its edge
                        .min_w(gpui::px(120.))
                        .text_color(p.muted)
                        .child(tr!("Pictures from the internet are blocked to protect your privacy.")),
                );
        }
        // "Show as plain text" is in the "..." of the header, here only the way back
        if view.text_only {
            bar = bar.child(div().flex_1()).child(
                Button::new("text-view")
                    .label(tr!("Formatted view"))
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
                return col.child(t).children(self.sel_mt_card(p, cx)).into_any_element();
            }
            col = col.child(t);
        }
        // the same mail in a other account (All inboxes): say where a reply goes out
        if let Some(line) = self.twins_line(&m.id, p, cx) {
            col = col.child(line);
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
                // a mail drawn up to WIDTH_SLACK smaller is reused, the page colour still
                // fills the hole pane so no strip stays at the right next to the warnings
                .w_full()
                .min_w(gpui::px(w))
                .h(gpui::px(h))
                .flex_none()
                // no frame of its own, the card around the mail is the only border
                .bg(crate::mail_view::page_color(view.dark, d.native.is_some()));
            page = match &d.native {
                Some(n) => page.children(super::super::native_page::elements(n, w, h)),
                None => page.child(
                    gpui::img(d.image.clone())
                        .w(gpui::px(w))
                        .h(gpui::px(h)),
                ),
            };
            // The selection is worked out while the picture is drawn, with where it is
            // at that moment: a place kept from an earlier frame was stale after a scroll
            // and every press landed on the first letter. The mouse only keeps its window
            // points, the canvas turns them into text and paints the light behind it.
            page = page.child(super::super::selection::layer(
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
                        let start = super::super::drag_scroll::DragView::auto(this).press(&this.find.scroll, ev.position, ev.modifiers.shift);
                        this.mail_pts = Some((start, ev.position));
                        (this.keys_on_list, this.mail_sel) = (false, None);
                        this.keys_on_thread = false;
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
                    // selected text and a service set: its translation in a card at the mouse
                    let at = window.mouse_position();
                    let t = this.clone();
                    let has_sel = this.upgrade().is_some_and(|e| e.read(cx).selected_mail_text().is_some());
                    let can_mt = has_sel && this.upgrade().is_some_and(|e| e.read(cx).mt_ready());
                    let menu = if can_mt {
                        menu.item(
                            gpui_kit::component::menu::PopupMenuItem::new(tr!("Translate selection"))
                                .icon(IconName::Languages)
                                .on_click(move |_, _, cx| {
                                    let _ = t.update(cx, |s, cx| s.translate_selection(at, cx));
                                }),
                        )
                        .separator()
                    } else {
                        menu
                    };
                    // a picture under the mouse (native drawn mails only) gets its own items
                    let page_at = menu_origin.get().map(|origin| {
                        let at = window.mouse_position() - origin;
                        (f32::from(at.x), f32::from(at.y))
                    });
                    let picture = page_at.and_then(|(x, y)| menu_drawn.picture_under(x, y));
                    // the link from where the mouse is, the hover state is often gone by now
                    let link = page_at
                        .and_then(|(x, y)| menu_drawn.link_under(x, y))
                        .or_else(|| this.upgrade().and_then(|e| e.read(cx).hover_link.clone()));
                    // a picture has its own copy, Copy there does not take the link of it
                    let copy_link = (!has_sel && picture.is_none()).then(|| link.clone()).flatten();
                    let menu = match picture {
                        Some(img) => {
                            let (c, s, o) = (this.clone(), this.clone(), this.clone());
                            let img2 = img.clone();
                            let at = window.mouse_position();
                            menu.item(
                                gpui_kit::component::menu::PopupMenuItem::new(tr!("View picture"))
                                    .icon(IconName::Maximize)
                                    .on_click(move |_, window, cx| {
                                        let _ = o.update(cx, |sh, cx| sh.show_picture_at(at, false, window, cx));
                                    }),
                            )
                            .item(
                                gpui_kit::component::menu::PopupMenuItem::new(tr!("Copy picture"))
                                    .icon(IconName::Copy)
                                    .on_click(move |_, _, cx| {
                                        let img = img.clone();
                                        let _ =
                                            c.update(cx, |sh, cx| sh.copy_mail_picture(img, cx));
                                    }),
                            )
                            .item(
                                gpui_kit::component::menu::PopupMenuItem::new(tr!("Save picture as..."))
                                    .icon(IconName::Save)
                                    .on_click(move |_, _, cx| {
                                        let img = img2.clone();
                                        let _ =
                                            s.update(cx, |sh, cx| sh.save_mail_picture(img, cx));
                                    }),
                            )
                            .separator()
                        }
                        None => {
                            // open goes the same way as a click, with the check on a link
                            // text that names a other site
                            let menu = match link.clone() {
                                Some(url) => {
                                    let o = this.clone();
                                    menu.item(
                                        gpui_kit::component::menu::PopupMenuItem::new(tr!("Open in browser"))
                                            .icon(IconName::ExternalLink)
                                            .on_click(move |_, _, cx| {
                                                let _ = o.update(cx, |s, cx| s.open_mail_link(&url, cx));
                                            }),
                                    )
                                }
                                None => menu,
                            };
                            super::super::link_unwrap::link_items(menu, link, !has_sel)
                        }
                    };
                    // no selection: Copy takes the link under the mouse, without one there
                    // is nothing to copy and it is grey, so it never silently does nothing
                    let can_copy = has_sel || copy_link.is_some();
                    menu.item(
                        gpui_kit::component::menu::PopupMenuItem::new(tr!("Copy"))
                            .icon(IconName::Copy)
                            .disabled(!can_copy)
                            .on_click(move |_, _, cx| {
                                let link = copy_link.clone();
                                let _ = a.update(cx, |s, cx| match link {
                                    Some(url) => s.copy_mail_link(&url, cx),
                                    None => s.copy_mail_text(cx),
                                });
                            }),
                    )
                    .item(
                        gpui_kit::component::menu::PopupMenuItem::new(tr!("Select all")).icon(IconName::MousePointerClick).on_click(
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
                            .tooltip(if folded { tr!("Show the old mail") } else { tr!("Hide the old mail") })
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
                        .child(tr!("Very long mail, only the first part is shown."))
                        .child(
                            Button::new("show-rest-text")
                                .label(tr!("Show all as plain text"))
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mail_view.text_only = true;
                                    cx.notify();
                                })),
                        ),
                );
            }
            return col.children(self.sel_mt_card(p, cx)).into_any_element();
        }

        if view.busy && !view.text_only {
            col = col.child(crate::ui::busy(tr!("Opening the mail..."), p));
        }
        if let Some(e) = &view.error {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(p.danger)
                    .child(tr!("Could not draw the mail as HTML: {e}", e = e)),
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
            cleaned = super::super::boxtext::rich_without_table_lines(rich);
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
                .child(super::super::plain_select::plain_view("plain-body", &text))
        } else if has_rich {
            div()
                .line_height(gpui::relative(1.5))
                .child(super::super::rich::rich_text(
                    rich,
                    p,
                    self.find_query(cx).as_deref(),
                    cx.entity().downgrade(),
                ))
        } else if self.body.is_none() && self.body_loading {
            // the spinner, like the other pages that wait for the server
            crate::ui::busy(tr!("Loading the message..."), p)
        } else {
            let text: SharedString = match (&self.body, self.body_loading) {
                // still being drawn: a table as text was a box of lines for a moment
                (Some(b), _) if !b.text.trim().is_empty() && waiting => {
                    super::super::boxtext::without_table_lines(&self.plain_body_text(b, cap)).into()
                }
                (Some(b), _) if !b.text.trim().is_empty() => self.plain_body_text(b, cap),
                (Some(_), _) => tr!("(empty message)").into(),
                (None, true) => tr!("Loading the message...").into(),
                (None, false) => m.preview.clone().into(),
            };
            // find colours its hits in the plain text too
            let hits = self
                .find_query(cx)
                .map(|q| super::super::find::text_hits(&text, &q))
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
                    tr!("The rest of the mail shows when it is drawn...")
                } else {
                    tr!("Very long mail, the rest is left out here.")
                }))
            })
            .children(self.sel_mt_card(p, cx))
            .into_any_element()
    }

    pub(super) fn attachment_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut row = h_flex().gap_2().flex_wrap();
        // many files: the first ones and a button for the rest, like outlook. 15 of them
        // took the whole pane and the mail itself was out of view
        let many = self.attachments.len() > ATT_FIRST + 2 && !self.attachments_all;
        let shown = if many { ATT_FIRST } else { self.attachments.len() };
        let shell = cx.entity().downgrade();
        let (mid, list) = (self.selected_message.clone().unwrap_or_default(), std::rc::Rc::new(self.attachments.clone()));
        let (sh, m2, l2) = (shell.clone(), mid.clone(), list.clone());
        let saved = std::rc::Rc::new(crate::att_cards::saved_map(self, &self.active_id, &mid, &list));
        let cards = crate::att_cards::Cards {
            place: "r",
            account: self.active_id.clone(),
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
                    .label(trn!(
                        self.attachments.len(),
                        "Show all {n} attachment ({size})",
                        "Show all {n} attachments ({size})",
                        size = size_label(total.max(1))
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
