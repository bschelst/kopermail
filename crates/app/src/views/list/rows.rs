// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One mail as a row, with its check box, frame and hover buttons.

use lang::{tr, trn};
use super::*;

/// The account of a mail in All inboxes: a dot in its colour and its short name.
fn account_tag(tag: &(SharedString, gpui::Hsla), p: &Palette) -> gpui::Div {
    h_flex()
        .flex_none()
        .max_w(crate::theme::spx(ACCOUNT_TAG_W))
        .gap_1()
        .items_center()
        .child(div().flex_none().size_2().rounded_full().bg(tag.1))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(p.muted)
                .child(tag.0.clone()),
        )
}

/// The same mail is in a other account too: two papers, the accounts in the tooltip.
fn twin_mark(i: usize, tip: &SharedString, p: &Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("twin-mark", i))
        .flex_none()
        .text_color(p.muted)
        .child(IconName::Files)
        .tooltip({
            let tip = tip.clone();
            move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
}

/// An account without its own colour: always the same one of the palette for it,
/// else all those accounts had the same grey dot.
pub(super) fn fallback_account_color(account: &str) -> gpui::Hsla {
    let pal = super::super::ACCOUNT_PALETTE;
    let n = account
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let (_, h, s, l) = pal[n as usize % pal.len()];
    gpui::hsla(h, s, l, 1.)
}

/// a line of the row at the normal text size, and the gap between two
const ROW_LINE: f32 = 23.;
const ROW_GAP: f32 = 2.;

/// How far the picture is from the top of the row: in the middle of the sender and the
/// subject, in the wide row that is one line. It hung against the top edge before.
fn face_top(pad: f32, face: f32, wide: bool, text_scale: f32) -> f32 {
    let lines = if wide { ROW_LINE } else { 2. * ROW_LINE + ROW_GAP };
    (pad + (lines * text_scale - face) / 2.).max(0.)
}

// one row has this many parts, a struct for them would only move the list
#[allow(clippy::too_many_arguments)]
pub(super) fn message_row(
    i: usize,
    m: &MessageSummary,
    selected: bool,
    // mails in the conversation, if it is opened in the list, and its key
    (count, open, conv): (usize, bool, &str),
    dots: &[gpui::Hsla],
    look: RowLook,
    face: Face,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let who = crate::list_view::row_name(m, look.show_to);
    let RowLook { compact, fmt, .. } = look;
    let unread = !m.is_read;
    let mut subject_line = h_flex().gap_2().min_w_0().child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(face.tint.unwrap_or(if unread { p.accent } else { p.text }))
            .child(SharedString::from(if m.subject.is_empty() {
                tr!("(no subject)").to_string()
            } else {
                m.subject.clone()
            })),
    );
    for color in dots.iter().take(4) {
        subject_line = subject_line.child(div().size_2().bg(*color));
    }
    if count > 1 {
        subject_line = subject_line.child(conv_count(i, conv, count, p, cx));
    }
    // like outlook: an @ when I am mentioned in it
    if m.mentioned {
        subject_line = subject_line.child(
            div()
                .text_color(p.accent)
                .font_weight(FontWeight::BOLD)
                .child("@"),
        );
    }
    if m.high_importance {
        subject_line = subject_line.child(
            div()
                .text_color(p.danger)
                .font_weight(FontWeight::BOLD)
                .child("!"),
        );
    }
    if m.is_draft {
        subject_line = subject_line.child(div().flex_none().text_xs().text_color(p.danger).child(tr!("[Draft]")));
    }
    if m.has_attachments {
        subject_line = subject_line.child(div().text_color(p.muted).child(IconName::Paperclip));
    }
    // replied or forwarded, like the arrow outlook shows
    match m.verb {
        1 => subject_line = subject_line.child(div().text_color(p.muted).child(IconName::Reply)),
        2 => subject_line = subject_line.child(div().text_color(p.muted).child(IconName::Forward)),
        _ => {}
    }
    if m.pinned {
        subject_line = subject_line.child(div().text_color(p.accent).child(IconName::Pin));
    }
    if m.flagged {
        subject_line = subject_line.child(div().text_color(p.flag).child(IconName::Flag));
    }
    // the arrow that opens the conversation, in front of the sender
    let mut chevron = if count > 1 {
        Some(conv_chevron(i, conv, open, p, cx).into_any_element())
    } else {
        // only the wide rows keep a empty slot, there the sender is a column that has to line up.
        // in the narrow row it was just a gap in front of the name
        (look.wide && look.arrow_slot).then(|| div().flex_none().w(px(16.)).into_any_element())
    };
    let mut row = if look.wide {
        // From | subject and preview | date, one line
        let preview = look.preview && !m.preview.trim().is_empty();
        v_flex().pl_3().pr_4().py(px(6.)).child(
            h_flex()
                .gap_3()
                .child(
                    h_flex()
                        .w(crate::theme::spx(WIDE_NAME))
                        .flex_none()
                        .min_w_0()
                        .gap_1()
                        .children(chevron.take())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(unread, |d| d.font_weight(FontWeight::BOLD))
                                .when_some(face.tint, |d, c| d.text_color(c))
                                .child(SharedString::from(who.clone())),
                        ),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .child(subject_line.min_w_0().max_w(gpui::relative(0.6)))
                        .when(preview, |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(list_preview(&m.preview)),
                            )
                        }),
                )
                .children(face.twin.as_ref().map(|t| twin_mark(i, t, p)))
                .children(face.account.as_ref().map(|t| account_tag(t, p)))
                .child(
                    div()
                        .w(crate::theme::spx(WIDE_DATE))
                        .flex_none()
                        .text_right()
                        .text_xs()
                        .text_color(p.muted)
                        .child(short_date(m.received, fmt)),
                ),
        )
    } else {
        v_flex()
            .gap_0p5()
            .pl_3()
            .pr_4()
            .py(if compact { gpui::px(4.) } else { gpui::px(8.) })
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex().min_w_0().gap_1().children(chevron.take()).child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(unread, |d| d.font_weight(FontWeight::BOLD))
                                .when_some(face.tint, |d, c| d.text_color(c))
                                .child(SharedString::from(who.clone())),
                        ),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .items_center()
                            .children(face.twin.as_ref().map(|t| twin_mark(i, t, p)))
                            .children(face.account.as_ref().map(|t| account_tag(t, p)))
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(short_date(m.received, fmt)),
                            ),
                    ),
            )
            .child(subject_line)
    };
    if !compact && look.preview && !look.wide {
        row = row.child(
            div()
                .text_sm()
                .text_color(p.muted)
                .truncate()
                .child(list_preview(&m.preview)),
        );
    }
    // the attached picture, small, like outlook shows it under the mail
    if let Some(img) = face.thumb.clone().filter(|_| !compact) {
        row = row.child(
            // a fixed box around it: gpui sets the ratio of the picture once it is
            // decoded, then a square one grew to 120x120 over the next mail
            div().pt_1().child(
                div()
                    .flex_none()
                    .w(px(THUMB_W))
                    .h(px(THUMB_H))
                    .overflow_hidden()
                    .child(
                        gpui::img(img)
                            .size_full()
                            .object_fit(gpui::ObjectFit::Contain)
                            .rounded_md(),
                    ),
            ),
        );
    }
    let group = SharedString::from(format!("row-{i}"));
    let check_id = m.id.clone();
    let face_size = if look.wide { 24. } else { 32. };
    let pad = if look.wide { 6. } else if compact { 4. } else { 8. };
    let left = div()
        .relative()
        .flex_none()
        .size(px(face_size))
        .mt(px(face_top(pad, face_size, look.wide, crate::theme::line_scale())))
        .child(
            div()
                .absolute()
                .inset_0()
                .when(face.checking, |d| d.opacity(0.))
                .group_hover(group.clone(), |s| s.opacity(0.))
                .child(super::super::avatar::avatar(
                    &who, face.photo, face_size, face.scale,
                )),
        )
        .child(
            check_cell(i, check_id, face.checked, p, cx)
                .absolute()
                .inset_0()
                .when(!face.checking, |d| d.opacity(0.))
                .group_hover(group, |s| s.opacity(1.)),
        );
    let row = h_flex()
        .items_start()
        .gap_3()
        .pl_2()
        .child(left)
        .child(row.flex_1().min_w_0().pl_0());
    row_frame(i, m, selected, Frame::List, face.drag_ids, row, p, cx)
}

/// The small arrow in front of a conversation row: open or close it in the list.
pub(in crate::views) fn conv_chevron(
    i: usize,
    conv: &str,
    open: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let conv = conv.to_owned();
    let ink = p.text;
    div()
        .id(("conv-chevron", i))
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(p.muted)
        .hover(move |s| s.text_color(ink))
        .on_click(cx.listener(move |this, _, _, cx| {
            // only the conversation, the row under it should not open
            cx.stop_propagation();
            this.toggle_conversation(&conv, cx);
        }))
        .child(
            gpui_kit::component::Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.)),
        )
}

/// The number of mails in a conversation, a click opens or closes it like the arrow.
pub(in crate::views) fn conv_count(
    i: usize,
    conv: &str,
    count: usize,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let conv = conv.to_owned();
    let hover = p.raised;
    div()
        .id(("conv-count", i))
        .flex_none()
        .px_1()
        .text_xs()
        // the normal line is higher then the row of the column view, its top border was cut
        .line_height(gpui::relative(1.35))
        .text_color(p.muted)
        .border_1()
        .border_color(p.border)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_conversation(&conv, cx);
        }))
        .child(count.to_string())
}

/// size of the sender picture in a row under a conversation
const CHILD_FACE: f32 = 20.;

/// One mail under a opened conversation in the normal list: smaller and indented, with
/// sender, folder when it is a other one, date and size, and under it the first words.
#[allow(clippy::too_many_arguments)]
pub(super) fn conv_child_row(
    i: usize,
    m: &MessageSummary,
    selected: bool,
    look: RowLook,
    folder: Option<String>,
    face: (Option<std::sync::Arc<super::super::avatar::Pic>>, f32),
    drag_ids: Rc<[String]>,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let unread = !m.is_read;
    let who = crate::list_view::row_name(m, look.show_to);
    let (photo, scale) = face;
    let pic = super::super::avatar::avatar(&who, photo, CHILD_FACE, scale);
    // the first words of the mail, so you see what this one said, the line had only a name
    let preview = list_preview(&m.preview);
    let top = h_flex()
        .items_center()
        .gap_2()
        // same red mark as the top row, so a draft in the conversation is seen as one
        .when(m.is_draft, |d| {
            d.child(div().flex_none().text_xs().text_color(p.danger).child(tr!("[Draft]")))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if unread { p.accent } else { p.text })
                .when(unread, |d| d.font_weight(FontWeight::BOLD))
                .child(SharedString::from(who)),
        )
        .when_some(folder, |d, f| {
            d.child(
                div()
                    .flex_none()
                    .max_w(crate::theme::spx(120.))
                    .truncate()
                    .text_xs()
                    .text_color(p.muted)
                    .child(SharedString::from(f)),
            )
        })
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(p.muted)
                .child(short_date(m.received, look.fmt)),
        )
        .child(
            div()
                .flex_none()
                .w(crate::theme::spx(56.))
                .text_right()
                .text_xs()
                .text_color(p.muted)
                .child(super::super::list_columns::size_label(m.size)),
        );
    // past the avatar column of the conversation (pl_2, picture, gap), then a small
    // picture of this sender where the arrow and the name of the top row start
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .child(top)
        .when(!preview.is_empty(), |d| {
            d.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(p.muted)
                    .child(preview),
            )
        });
    let row = h_flex()
        .items_start()
        .gap_2()
        .pl(px(8. + 32. + 12.))
        .pr_4()
        .py(px(3.))
        .text_sm()
        .child(div().flex_none().mt_0p5().child(pic))
        .child(text);
    row_frame(i, m, selected, Frame::Child, drag_ids, row, p, cx)
}

/// The check box that picks a mail without opening it.
pub(in crate::views) fn check_cell(
    i: usize,
    id: String,
    checked: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> gpui::Stateful<Div> {
    div()
        .id(("check", i))
        .flex()
        .items_center()
        .justify_center()
        .on_click(cx.listener(move |this, _, _, cx| {
            // the box only picks, it does not open the mail
            cx.stop_propagation();
            this.toggle_check(id.clone());
            cx.notify();
        }))
        .child(
            div()
                .size(px(18.))
                .border_1()
                .rounded_sm()
                .border_color(if checked { p.accent } else { p.muted })
                .when(checked, |d| d.bg(p.accent).text_color(p.on_accent))
                .bg(if checked { p.accent } else { p.surface })
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .when(checked, |d| d.child(IconName::Check)),
        )
}

/// What every mail row does, in both list views: click, double click, drag to a
/// folder, right click menu, unread bar and selected color. The columns view has a
/// thin line under each row and its own hover buttons in the cells.
#[allow(clippy::too_many_arguments)]
pub(in crate::views) fn row_frame(
    i: usize,
    m: &MessageSummary,
    selected: bool,
    frame: Frame,
    drag_ids: Rc<[String]>,
    content: impl IntoElement,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let id = m.id.clone();
    let menu_id = id.clone();
    let tab_id = id.clone();
    let unread = !m.is_read;
    let hover = p.raised;
    let group = SharedString::from(format!("row-{i}"));
    let this = cx.entity().downgrade();
    let drag_shell = this.clone();
    let columns = frame == Frame::Columns;
    let dragged = super::super::drag::DraggedMails {
        ids: drag_ids,
        label: if m.subject.is_empty() {
            tr!("(no subject)").to_owned()
        } else {
            m.subject.clone()
        },
    };
    div()
        .id(("msg", i))
        .group(group)
        // drag onto a folder to move it there
        .on_drag(dragged, move |d, _, _, cx| {
            let _ = drag_shell.update(cx, |s, cx| {
                s.rows_dragged.set(true);
                cx.notify();
            });
            let text = if d.ids.len() > 1 {
                trn!(d.ids.len(), "{n} message", "{n} messages")
            } else {
                d.label.clone()
            };
            cx.new(|_| super::super::drag::DragLabel(text))
        })
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, _, _, cx| {
                // "Open in new tab" of the menu puts this one back in the open tab
                this.mail_tabs.before_menu = this.selected_message.clone();
                // right click on a mail outside the picked ones works on that one mail
                // (also when it is the only tick: then it is about that one, so it opens)
                if !this.selection.contains(&menu_id) || this.bulk() && this.selection.len() == 1 {
                    this.selection.clear();
                    this.click_message(menu_id.clone(), false, false, cx);
                }
                cx.notify();
            }),
        )
        // middle click: the mail in a new tab, the open one stays in its tab
        .on_mouse_down(
            gpui::MouseButton::Middle,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let keep = this.selected_message.clone();
                this.open_in_new_tab(tab_id.clone(), keep, cx);
            }),
        )
        // the bar is its own div: as border it gave its colour also to the line under
        // the row, a unread mail had a accent line under it
        .pl(px(UNREAD_BAR))
        .border_b_1()
        .border_color(if columns {
            p.border
        } else {
            gpui::transparent_black()
        })
        .when(selected, |d| d.bg(p.selected))
        .cursor_pointer()
        // no hover colour on the open mail: hover wins over the selected colour, so the
        // row only lit up when the mouse went away, it looked like a delay
        .when(!selected, |d| d.hover(move |s| s.bg(hover)))
        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
            let mods = ev.modifiers();
            // a double click opens the mail in its own window, like outlook
            if ev.click_count() >= 2 && !mods.control && !mods.shift {
                this.open_mail_window(id.clone(), cx);
                return;
            }
            this.click_message(id.clone(), mods.control || mods.platform, mods.shift, cx);
            window.focus(&this.focus, cx);
            cx.notify();
        }))
        .relative()
        .when(unread, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(UNREAD_BAR))
                    .bg(p.accent),
            )
        })
        .child(content)
        .when(frame == Frame::List, |d| d.child(hover_strip(i, m, p, cx)))
        .context_menu(move |menu, window, cx| super::super::row_menu::row_menu(menu, &this, window, cx))
}

/// Like outlook: on the row under the mouse a few buttons at its right end, they work on
/// that mail without opening it. A flagged mail keeps its flag button in view.
fn hover_strip(
    i: usize,
    m: &MessageSummary,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let group = SharedString::from(format!("row-{i}"));
    let (read, flagged) = (m.is_read, m.flagged);
    let button = |key: &'static str, icon: IconName, tip: &'static str, color| {
        div()
            .id((key, i))
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .text_color(color)
            .cursor_pointer()
            .hover(|s| s.bg(p.raised))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .child(gpui_kit::component::Icon::new(icon).size(px(15.)))
    };
    let (id_r, id_f, id_d) = (m.id.clone(), m.id.clone(), m.id.clone());
    h_flex()
        .absolute()
        // left of the scrollbar, it lies over the list and took the click on delete
        .right(px(super::super::list_columns::SCROLL_GAP))
        .top_1()
        .gap_0p5()
        .p_0p5()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
        // hidden, not only see-through: an invisible button still took the click of
        // whoever clicked the time of a row
        .invisible()
        .group_hover(group, |s| s.visible())
        .child(
            button(
                "row-read",
                if read {
                    IconName::Mail
                } else {
                    IconName::MailOpen
                },
                if read {
                    tr!("Mark as unread")
                } else {
                    tr!("Mark as read")
                },
                p.muted,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_read(&id_r, !read, cx);
                cx.notify();
            })),
        )
        .child(
            button(
                "row-flag",
                IconName::Flag,
                if flagged { tr!("Clear flag") } else { tr!("Flag") },
                if flagged { p.flag } else { p.muted },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_flag_of(id_f.clone(), cx);
                cx.notify();
            })),
        )
        .child(
            button("row-delete", IconName::Trash, tr!("Delete"), p.muted).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_message_id(id_d.clone(), None, cx);
                    cx.notify();
                },
            )),
        )
}

/// The left of a row: the sender picture, or a check box while picking mails.
pub(super) struct Face {
    pub(super) photo: Option<std::sync::Arc<super::super::avatar::Pic>>,
    /// the picture attached to the mail, small, shown under the row
    pub(super) thumb: Option<std::sync::Arc<gpui::Image>>,
    pub(super) scale: f32,
    /// some mails are checked, all rows show their box
    pub(super) checking: bool,
    pub(super) checked: bool,
    /// what a drag of this row takes along
    pub(super) drag_ids: Rc<[String]>,
    /// All inboxes: the account the mail is from, its name and colour
    pub(super) account: Option<(SharedString, gpui::Hsla)>,
    /// All inboxes: the same mail is in a other account too, "Also in: X"
    pub(super) twin: Option<SharedString>,
    /// the colour of a colour rule that fits this mail
    pub(super) tint: Option<gpui::Hsla>,
}

#[derive(Clone, Copy)]
pub(super) struct RowLook {
    pub(super) compact: bool,
    pub(super) fmt: (TimeFormat, settings::DateStyle),
    /// Sent and Drafts: the To names instead of the sender
    pub(super) show_to: bool,
    /// the text line under the subject (View > Message preview)
    pub(super) preview: bool,
    /// reading pane below or off: one line per mail in columns, like outlook
    pub(super) wide: bool,
    /// a conversation is in the list: every name keeps room for its arrow, so the
    /// names stay under each other
    pub(super) arrow_slot: bool,
}

/// How a row sits in the list: a column row, a normal row or a small mail under a
/// opened conversation (no hover buttons, they do not fit on it).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum Frame {
    Columns,
    List,
    Child,
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_picture_is_in_the_middle_of_sender_and_subject() {
        // normal row: text from 8 to 56, so the picture of 32 from 16 to 48
        assert_eq!(super::face_top(8., 32., false, 1.), 16.);
        assert_eq!(super::face_top(4., 32., false, 1.), 12.);
        assert_eq!(super::face_top(6., 24., true, 1.), 5.5);
        assert!(super::face_top(8., 32., false, 1.7) > 16.);
        // small text (10): the two lines are 34 high, the picture goes up with them
        let small = super::face_top(8., 32., false, 10. / 14.);
        assert!((small - 9.1).abs() < 0.2, "{small}");
    }
}
