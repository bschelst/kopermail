// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The reading pane around it and the list of a conversation.

use lang::{tr, trn};
use super::*;

/// the face in front of a mail of the conversation, smaller than in the mail list
const THREAD_FACE: f32 = 22.;
/// a pane with less width shows only name and date in the conversation, no first words
const THREAD_TEXT_FROM: f32 = 500.;

impl Shell {
    /// The rows are direct children of the box that scrolls: the arrow keys ask the
    /// scroll handle to show row n + 1, the title is the first one.
    fn thread_list(&self, current: &str, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let fmt = self.settings.regional.time_format;
        let style = self.settings.regional.date_style;
        let mut list = v_flex()
            .id("thread-panel")
            .gap_0p5()
            .pt_2()
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(p.muted)
                    .child(trn!(self.thread.len(), "Conversation \u{b7} {n} message", "Conversation \u{b7} {n} messages")),
            );
        let previews: Vec<String> = self
            .thread
            .iter()
            .map(|m| m.preview.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        // 0 before the first frame. Next to the assistant panel there is no room for the text
        let w = self.reader_pane_w.get();
        let narrow = w > 0. && w < THREAD_TEXT_FROM * self.scale;
        // the same warning banner on top of every mail says nothing, the new text does
        let cut = shared_lead(&previews);
        // newest on top, like the mail list
        for i in super::super::thread_keys::newest_first(&self.thread) {
            let m = &self.thread[i];
            let id = m.id.clone();
            let here = m.id == current;
            let hover = p.raised;
            let preview = previews[i][cut..].trim_start().to_owned();
            list = list.child(
                h_flex()
                    .id(("thread", i))
                    // with more rows than room they scroll, not shrink
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(here, |d| d.bg(p.selected))
                    .when(!here, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_from_thread(id.clone(), cx);
                    }))
                    // a small face, like in the mail list
                    .child(crate::views::avatar::avatar(
                        &m.from,
                        self.photos.get(&m.from_address),
                        THREAD_FACE,
                        self.scale,
                    ))
                    .child(
                        div()
                            .w(gpui::px(160.))
                            // in a narrow pane the name has all the room, a text of two dots
                            // said nothing
                            .when(narrow, |d| d.flex_1().min_w_0())
                            .when(!narrow, |d| d.flex_none())
                            .truncate()
                            .when(here, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(SharedString::from(m.from.clone())),
                    )
                    .when(!narrow, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(p.muted)
                                .child(SharedString::from(preview)),
                        )
                    })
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
    pub(in crate::views) fn reader_pane(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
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

    /// The actions for a pick of more mails, right where the mail would be: else the
    /// user had to find them in the ribbon.
    fn many_buttons(&self, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id).icon(icon).label(label).small().outline()
        };
        h_flex()
            .gap_2()
            .flex_wrap()
            .justify_center()
            .child(button("many-read", IconName::MailOpen, tr!("Read or unread")).on_click(
                cx.listener(|s, _, _, cx| s.toggle_read_targets(cx)),
            ))
            .child(button("many-flag", IconName::Flag, tr!("Flag")).on_click(
                cx.listener(|s, _, _, cx| s.toggle_flag_targets(cx)),
            ))
            .child(button("many-move", IconName::FolderInput, tr!("Move to...")).on_click(
                cx.listener(|s, _, window, cx| s.open_move_jump(window, cx)),
            ))
            .child(button("many-archive", IconName::Archive, tr!("Archive")).on_click(
                cx.listener(|s, _, _, cx| s.move_targets(mail::MoveTarget::Archive, cx)),
            ))
            .child(button("many-delete", IconName::Trash, tr!("Delete")).on_click(
                cx.listener(|s, _, _, cx| s.delete_targets(false, cx)),
            ))
    }

    pub(super) fn reader_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.selection.len() > 1 {
            let root = v_flex().size_full().bg(p.bg);
            return crate::theme::backdrop(root, ::settings::ThemeArea::Reader, p, cx)
                .items_center()
                .justify_center()
                .text_color(p.muted)
                .gap_3()
                .child(trn!(self.selection.len(), "{n} mail selected", "{n} mails selected"))
                .child(self.many_buttons(cx))
                .child(div().text_sm().child(
                    tr!("The ribbon and the keys work on all of them too"),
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
                .child(tr!("Select a message to read it"));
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
                        .label(tr!("Continue writing"))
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
        if let Some(w) = self.sender_warning(&m.id, &m.from_address, p, cx) {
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
                            .child(tr!("Reply proposed by {who}", who = d.source)),
                    )
                    .child(SharedString::from(d.body.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new(("use-proposal", id as usize))
                                    .label(tr!("Use as reply"))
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
                                    .label(tr!("Discard"))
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
        // a draft is not answered, it has Continue writing
        if !m.is_draft {
            content = content.child(
                h_flex()
                    // narrow: the last one on the next line, it was cut off at the edge
                    .flex_wrap()
                    .gap_2()
                    .pt_2()
                    .child(answer(
                        "end-reply",
                        IconName::Reply,
                        tr!("Reply"),
                        ComposeKind::Reply,
                        cx,
                    ))
                    .child(answer(
                        "end-reply-all",
                        IconName::ReplyAll,
                        tr!("Reply all"),
                        ComposeKind::ReplyAll,
                        cx,
                    ))
                    .child(answer(
                        "end-forward",
                        IconName::Forward,
                        tr!("Forward"),
                        ComposeKind::Forward,
                        cx,
                    )),
            );
        }
        // the conversation under the mail, always on the same place: in the scroll it
        // came after the mail, so it jumped up and down with every mail length (and
        // after a long one it was out of view)
        // as high as its mails, up to the height the user dragged it to
        if !self.thread.is_empty() && self.scroll_thread_to_open() {
            // after this drawing, a notify in the middle of it is dropped
            let id = cx.entity_id();
            cx.defer(move |cx| cx.notify(id));
        }
        let thread = (!self.thread.is_empty()).then(|| {
            let scroll = &self.pane_ui.thread_scroll;
            // both parts of the last frame together, that sum does not move with the drag
            let pane = self.find.scroll.bounds().size.height + scroll.bounds().size.height;
            let cap = super::super::pane_grip::thread_cap(
                f32::from(self.pane_size(::settings::Pane::Thread)),
                f32::from(pane),
            );
            v_flex()
                .relative()
                .flex_none()
                .child(self.ai.float_free.thread_probe(cx.entity().downgrade()))
                .border_t_1()
                .border_color(p.border)
                .bg(p.bg)
                // a click in it gives it the arrows and the page keys
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        (this.keys_on_list, this.keys_on_thread) = (false, true);
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .child(
                    self.thread_list(&m.id, p, cx)
                        .max_h(gpui::px(cap))
                        .px_6()
                        .pb_2()
                        .overflow_y_scroll()
                        .track_scroll(scroll),
                )
                // always in view when there is more, on hover only nobody saw it
                .when(scroll.max_offset().y > gpui::px(0.5), |d| {
                    d.child(
                        div().absolute().inset_0().child(
                            gpui_kit::component::scroll::Scrollbar::vertical(scroll)
                                .mode(gpui_kit::component::scroll::ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                    )
                })
                .child(self.thread_grip(p, cx))
        });
        // the end of the mail can scroll above the assistant card. After the conversation,
        // the card starts higher with that one
        let room = self.float_room(f32::from(self.find.scroll.bounds().bottom()));
        let page = v_flex()
            .gap_4()
            .px_6()
            .pt_5()
            .pb(crate::theme::spx(20.) + gpui::px(room))
            // the whole pane like outlook, the drawn mail follows up to its own 1600
            .max_w(gpui::px(1600.))
            .child(subject)
            .child(content);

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
                // the place of the card comes from this height: without a new drawing it
                // stayed on the old one after the find bar was closed
                .child(self.ai.float_free.mail_probe(cx.entity().downgrade()))
                .child(
            div()
                .id("reader")
                .size_full()
                // a click anywhere in the mail, also next to the picture or on the
                // subject, gives PgUp/PgDn to the mail and not to the list anymore
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        if this.keys_on_list || this.keys_on_thread {
                            (this.keys_on_list, this.keys_on_thread) = (false, false);
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }
                    }),
                )
                .child(page).child(super::super::drag_scroll::follower(self, cx))
                .overflow_y_scrollbar()
                .track_scroll(&self.find.scroll),
                )
                // a wide mail: the sideways bar at the bottom of the pane, always in
                // view. At the end of the mail it was below the screen, nobody saw it
                .when(self.mail_x.max_offset().x > gpui::px(0.5), |d| {
                    // exact under the mail box: over the hole pane it began left of the
                    // mail and stopped before its right edge
                    let (left, width) = bar_span(self.find.scroll.bounds(), self.mail_x.bounds());
                    // the bounds are of the last frame: when they moved, once more so
                    // the bar is not one frame (or a resize long) behind
                    if self.mail_x_bar.replace((left, width)) != (left, width) {
                        cx.notify();
                    }
                    let bar = div().absolute().bottom_0().h(gpui::px(12.));
                    let bar = match width {
                        Some(w) => bar.left(left).w(w),
                        None => bar.left_0().right(gpui::px(12.)),
                    };
                    d.child(
                        bar.child(
                            gpui_kit::component::scroll::Scrollbar::horizontal(&self.mail_x)
                                .mode(gpui_kit::component::scroll::ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                    )
                }),
        )
        .children(thread)
    }
}

/// Where the sideways bar goes, from the pane and the mail box of the last frame:
/// (left in the pane, width). No width before the mail was laid out once, or when
/// the box is not inside the pane, then the bar takes the pane like before
fn bar_span(pane: gpui::Bounds<gpui::Pixels>, mail: gpui::Bounds<gpui::Pixels>) -> (gpui::Pixels, Option<gpui::Pixels>) {
    let left = mail.left() - pane.left();
    let fits = mail.size.width > gpui::px(40.)
        && left >= gpui::px(0.)
        && mail.right() <= pane.right() + gpui::px(0.5);
    if fits { (left, Some(mail.size.width)) } else { (gpui::px(0.), None) }
}

#[cfg(test)]
mod bar_tests {
    use super::bar_span;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn the_bar_follows_the_mail_box() {
        let pane = Bounds::new(point(px(300.), px(0.)), size(px(800.), px(600.)));
        let mail = Bounds::new(point(px(340.), px(80.)), size(px(700.), px(2000.)));
        assert_eq!(bar_span(pane, mail), (px(40.), Some(px(700.))));
        // not laid out yet
        assert_eq!(bar_span(pane, Bounds::default()).1, None);
        // a box wider than the pane is no box to follow
        let wide = Bounds::new(point(px(340.), px(80.)), size(px(900.), px(10.)));
        assert_eq!(bar_span(pane, wide).1, None);
    }
}
