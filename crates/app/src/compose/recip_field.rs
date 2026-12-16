// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The To, Cc and Bcc lines like outlook: a big Send at the left, the To / Cc buttons,
//! then the people as tokens (a circle, the name underlined, a ;) that wrap onto more
//! lines. Typing at the end adds somebody, ; , or Enter makes the text a token.

use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    IntoElement as _, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{self as kinput, Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::recips::{self, address_of, is_valid, shown_name};
use super::{AddressField, ComposeView};
use crate::theme::Palette;
use crate::views::avatar::Pic;

/// one line of tokens, the field grows to MAX_LINES of them and then scrolls
const LINE_H: f32 = 22.;
const MAX_LINES: f32 = 4.;
/// the To / Cc buttons, the Subject label is as wide
const BOOK_W: f32 = 80.;
const BOOK_H: f32 = 30.;
/// the big Send at the left, over the To and Cc lines
const SEND_W: f32 = 60.;
/// above and under each address line
const LINE_PAD: f32 = 3.;
/// the token field: one line of tokens and its padding, then the rule under it
const FIELD_H: f32 = LINE_H + 8.;
const RULE: f32 = 1.;
/// from the top of the To button to the bottom of the Cc button, like outlook (with
/// Bcc shown too it stays To and Cc). Made of the line sizes, it was 9 px too long.
const SEND_H: f32 = {
    let row = if BOOK_H > FIELD_H + RULE {
        BOOK_H
    } else {
        FIELD_H + RULE
    };
    2. * LINE_PAD + row + BOOK_H
};
const TOKEN_TEXT: f32 = 13.;
/// the first token in so its name lines up with the text of the subject input
const TOKEN_INSET: f32 = 6.;
/// the address book menu lists at most this many
const BOOK_MAX: usize = 200;

/// A token on the move to another line.
#[derive(Clone)]
pub(crate) struct DraggedRecipient {
    pub field: AddressField,
    pub index: usize,
}

const FIELDS: [AddressField; 3] = [AddressField::To, AddressField::Cc, AddressField::Bcc];

fn field_no(f: AddressField) -> usize {
    match f {
        AddressField::To => 0,
        AddressField::Cc => 1,
        AddressField::Bcc => 2,
    }
}

fn field_label(f: AddressField) -> &'static str {
    match f {
        AddressField::To => "To",
        AddressField::Cc => "Cc",
        AddressField::Bcc => "Bcc",
    }
}

/// A person in a list: avatar with its circle, the name, the address under it.
pub(crate) fn person_row(
    name: &str,
    addr: &str,
    photo: Option<Arc<Pic>>,
    scale: f32,
    selected: bool,
    p: &Palette,
) -> Div {
    let face = div()
        .relative()
        .flex_none()
        .size(px(36.))
        // no presence circle: we never know it, a grey "unknown" on every face was noise
        .child(crate::views::avatar::avatar(name, photo, 36., scale));
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .px(px(4.))
        .py(px(3.))
        .border_2()
        .border_color(gpui::transparent_black())
        .when(selected, |d| d.bg(p.selected).border_color(p.text))
        .child(face)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(crate::theme::spx(15.))
                        .truncate()
                        .child(SharedString::from(name.to_owned())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .truncate()
                        .child(SharedString::from(addr.to_owned())),
                ),
        )
}

/// Open card, copy, remove and move: the right click menu of a token.
fn token_menu(
    menu: PopupMenu,
    this: &WeakEntity<ComposeView>,
    f: AddressField,
    i: usize,
    addr: &str,
) -> PopupMenu {
    let open = this.clone();
    let rm = this.clone();
    let copy = addr.to_owned();
    let mut menu = menu
        .item(
            PopupMenuItem::new("Open contact card").on_click(move |_, _, cx| {
                let _ = open.update(cx, |v, cx| v.open_card(f, i, cx));
            }),
        )
        .item(
            PopupMenuItem::new("Copy address").on_click(move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()));
            }),
        )
        .item(PopupMenuItem::new("Remove").on_click(move |_, _, cx| {
            let _ = rm.update(cx, |v, cx| v.remove_token(f, i, cx));
        }))
        .separator();
    for to in FIELDS.into_iter().filter(|t| *t != f) {
        let mv = this.clone();
        menu = menu.item(
            PopupMenuItem::new(format!("Move to {}", field_label(to))).on_click(move |_, _, cx| {
                let _ = mv.update(cx, |v, cx| v.move_token(f, i, to, cx));
            }),
        );
    }
    menu
}

impl ComposeView {
    pub(super) fn field_input(&self, f: AddressField) -> Entity<InputState> {
        match f {
            AddressField::To => self.to.clone(),
            AddressField::Cc => self.cc.clone(),
            AddressField::Bcc => self.bcc.clone(),
        }
    }

    /// The tokens of a line and what is still typed, as text for `split_addresses`.
    pub(super) fn field_text(&self, f: AddressField, cx: &gpui::App) -> String {
        let pending = self.field_input(f).read(cx).value().to_string();
        self.recips.text_of(f, &pending)
    }

    /// The part before the last ; (or , after an address, or a new line of a paste)
    /// becomes tokens, the rest stays typed. Gives what stays.
    pub(super) fn take_finished(
        &mut self,
        f: AddressField,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let (done, rest) = recips::split_finished(text);
        if rest.len() == text.len() {
            return text.to_owned();
        }
        self.recips.add_text(f, done);
        let rest = rest.trim_start().to_owned();
        let keep = rest.clone();
        self.field_input(f)
            .update(cx, |s, cx| s.set_value(keep, window, cx));
        rest
    }

    /// Enter in a line: the typed text is a token, or the first suggestion when the text
    /// is no address yet (like outlook resolves a name).
    pub(super) fn enter_in_field(
        &mut self,
        f: AddressField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let st = self.field_input(f);
        let text = st.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let first = (self.suggest_for == Some(f) && !is_valid(text.trim()))
            .then(|| self.suggestions.first().cloned())
            .flatten();
        match first {
            Some(pick) => self.add_picked(f, &pick, cx),
            None => {
                self.recips.add_text(f, &text);
            }
        }
        st.update(cx, |s, cx| s.set_value("", window, cx));
        self.suggestions.clear();
        self.recipients_changed(cx);
        cx.notify();
    }

    /// After every change of the people: the selection stays in range, the work hours
    /// follow.
    pub(super) fn recipients_changed(&mut self, cx: &mut Context<Self>) {
        if let Some((f, i)) = self.tok_sel
            && i >= self.recips.list(f).len()
        {
            self.tok_sel = None;
        }
        self.follow_hours(cx);
    }

    pub(super) fn remove_token(&mut self, f: AddressField, i: usize, cx: &mut Context<Self>) {
        if self.recips.remove(f, i).is_some() {
            self.tok_sel = None;
            self.recipients_changed(cx);
            cx.notify();
        }
    }

    pub(super) fn move_token(
        &mut self,
        f: AddressField,
        i: usize,
        to: AddressField,
        cx: &mut Context<Self>,
    ) {
        if self.recips.move_to(f, i, to) {
            if to == AddressField::Bcc {
                self.show_bcc = true;
            }
            self.tok_sel = None;
            self.recipients_changed(cx);
            cx.notify();
        }
    }

    /// Backspace or Delete in a line. True when it went to a token.
    fn token_delete(&mut self, f: AddressField, back: bool, cx: &mut Context<Self>) -> bool {
        if let Some((sf, i)) = self.tok_sel
            && sf == f
        {
            self.remove_token(f, i, cx);
            return true;
        }
        if !back {
            return false;
        }
        // backspace in an empty input takes the last token
        let empty = self.field_input(f).read(cx).value().is_empty();
        let n = self.recips.list(f).len();
        if !empty || n == 0 {
            return false;
        }
        self.remove_token(f, n - 1, cx);
        true
    }

    /// Left and right walk over the tokens when nothing is typed. True when handled.
    fn token_arrow(&mut self, f: AddressField, left: bool, cx: &mut Context<Self>) -> bool {
        let empty = self.field_input(f).read(cx).value().is_empty();
        let n = self.recips.list(f).len();
        let sel = self.tok_sel.filter(|s| s.0 == f).map(|s| s.1);
        if n == 0 || (!empty && sel.is_none()) {
            return false;
        }
        let next = match (sel, left) {
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) => (i + 1 < n).then_some(i + 1),
            (None, true) => Some(n - 1),
            (None, false) => return false,
        };
        self.tok_sel = next.map(|i| (f, i));
        cx.notify();
        true
    }

    /// The photo the main window has for an address.
    pub(super) fn photo_of(&self, addr: &str, cx: &gpui::App) -> Option<Arc<Pic>> {
        let shell = self.shell.upgrade()?;
        shell.read(cx).photos.get(addr)
    }

    fn token(
        &self,
        f: AddressField,
        i: usize,
        entry: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = shown_name(entry);
        let addr = address_of(entry);
        let valid = is_valid(entry);
        let selected = self.tok_sel == Some((f, i));
        let tip = SharedString::from(if valid {
            entry.trim().to_owned()
        } else {
            format!("Not a valid address: {}", entry.trim())
        });
        let this = cx.entity().downgrade();
        let drag_name = name.clone();
        let hover_name = name.clone();
        let danger = p.danger;
        h_flex()
            .id(("recip-tok", field_no(f) * 100_000 + i))
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(crate::theme::spx(LINE_H))
            .px(px(2.))
            .mr(px(3.))
            .rounded_sm()
            .cursor_pointer()
            .text_size(crate::theme::spx(TOKEN_TEXT))
            .when(selected, |d| d.bg(p.selected))
            // the ; right after the name, the space comes after it like outlook
            .child(
                h_flex()
                    .child(
                        div()
                            .underline()
                            .when(!valid, |d| d.text_color(danger))
                            .child(SharedString::from(name)),
                    )
                    .child(";"),
            )
            // a good address gets the same contact card on hover as the reader, only
            // a wrong one keeps the tip that says what is wrong
            .when(!valid && !selected && self.card.is_none(), |d| {
                d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .when(valid, |d| {
                let (place, name2, addr2) =
                    (self.hover_place(cx), hover_name.clone(), address_of(entry));
                d.on_hover(cx.listener(move |_, over: &bool, window, cx| {
                    if *over {
                        let t = crate::hover_card::Target {
                            name: name2.clone(),
                            addr: addr2.clone(),
                            mail: place.clone(),
                            at: window.mouse_position(),
                            unverified: false,
                        };
                        crate::hover_card::name_enter(&place, t, cx);
                    } else {
                        crate::hover_card::name_leave(&place, cx);
                    }
                }))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |v, _, _, cx| {
                    v.tok_sel = Some((f, i));
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| {
                v.tok_sel = Some((f, i));
                if ev.click_count() >= 2 {
                    v.open_card(f, i, cx);
                }
                v.field_input(f).update(cx, |s, cx| s.focus(window, cx));
                cx.notify();
            }))
            .on_drag(
                DraggedRecipient { field: f, index: i },
                move |_, _, _, cx| cx.new(|_| crate::views::drag::DragLabel(drag_name.clone())),
            )
            .context_menu(move |menu, _, _| token_menu(menu, &this, f, i, &addr))
            .into_any_element()
    }

    /// the hover card of this compose, each compose window its own
    pub(super) fn hover_place(&self, cx: &Context<Self>) -> String {
        format!("c:{}", cx.entity_id())
    }

    /// The tokens of one line and the input after them, wrapping, at most 4 lines high.
    fn token_field(&self, f: AddressField, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let st = self.field_input(f);
        let mut wrap = div()
            .id(("recip-field", field_no(f)))
            .flex()
            .flex_wrap()
            .items_center()
            .w_full()
            .min_h(crate::theme::spx(FIELD_H))
            .max_h(crate::theme::spx(LINE_H * MAX_LINES + 8.))
            .overflow_y_scroll()
            .py(px(4.))
            // a token has 2 px padding, the input 8: the names start where the subject
            // text starts. empty, the input itself is first and needs nothing
            .when(!self.recips.list(f).is_empty(), |d| d.pl(px(TOKEN_INSET)));
        for (i, e) in self.recips.list(f).iter().enumerate() {
            wrap = wrap.child(self.token(f, i, e, p, cx));
        }
        let focus = st.clone();
        wrap.child(
            div()
                .flex_1()
                .min_w(crate::theme::spx(120.))
                .h(crate::theme::spx(LINE_H))
                .flex()
                .items_center()
                .text_size(crate::theme::spx(TOKEN_TEXT))
                // the padding of the input is no extra gap after a name
                .when(!self.recips.list(f).is_empty(), |d| d.ml(px(-TOKEN_INSET)))
                .child(Input::new(&st).appearance(false).small()),
        )
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            focus.update(cx, |s, cx| s.focus(window, cx));
        })
        // the keys on tokens go first, else the input gets them
        .capture_action(cx.listener(move |v, _: &kinput::Backspace, _, cx| {
            if v.token_delete(f, true, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |v, _: &kinput::Delete, _, cx| {
            if v.token_delete(f, false, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |v, _: &kinput::MoveLeft, _, cx| {
            if v.token_arrow(f, true, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |v, _: &kinput::MoveRight, _, cx| {
            if v.token_arrow(f, false, cx) {
                cx.stop_propagation();
            }
        }))
        .into_any_element()
    }

    /// The To / Cc / Bcc button: opens the contacts to pick from, like outlook.
    fn book_button(&self, f: AddressField, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let id = match f {
            AddressField::To => "book-to",
            AddressField::Cc => "book-cc",
            AddressField::Bcc => "book-bcc",
        };
        Button::new(id)
            .label(field_label(f))
            .small()
            .outline()
            .w(crate::theme::spx(BOOK_W))
            .h(crate::theme::spx(BOOK_H))
            // not in the Tab order, Tab hops between the fields like outlook
            .tab_stop(false)
            .tooltip("Pick people from your contacts")
            .dropdown_menu(move |menu, _, cx| {
                let Some(v) = view.upgrade() else {
                    return menu;
                };
                let people = v.update(cx, |v, cx| v.address_book(cx));
                if people.is_empty() {
                    return menu.item(
                        PopupMenuItem::new("Loading your contacts, open this again in a moment")
                            .disabled(true),
                    );
                }
                people.into_iter().take(BOOK_MAX).fold(
                    menu.max_h(px(360.)).scrollable(true),
                    |m, who| {
                        let v = view.clone();
                        let pick = who.clone();
                        m.item(PopupMenuItem::new(who).on_click(move |_, window, cx| {
                            let _ =
                                v.update(cx, |v, cx| v.add_address(f, pick.clone(), window, cx));
                        }))
                    },
                )
            })
            .into_any_element()
    }

    /// One line: the button, then the tokens with a thin rule under them. A token
    /// dropped on it moves there.
    fn recip_line(
        &self,
        f: AddressField,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let over = p.selected;
        let on = has_focus(&self.field_input(f), window, cx);
        h_flex()
            .items_start()
            .gap_3()
            .py(px(LINE_PAD))
            .child(self.book_button(f, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .border_b_1()
                    .border_color(p.border)
                    .children(focus_rule(on, px(0.), p))
                    .drag_over::<DraggedRecipient>(move |s, _, _, _| s.bg(over))
                    .on_drop(cx.listener(move |v, d: &DraggedRecipient, _, cx| {
                        v.move_token(d.field, d.index, f, cx);
                    }))
                    .flex()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(self.token_field(f, p, cx)))
                    // Bcc at the end of the To line like outlook, not up in the bar
                    .when(f == AddressField::To, |d| {
                        d.child(div().flex_none().pt(px(6.)).child(self.cc_bcc_toggles(cx)))
                    }),
            )
    }

    /// The suggestions under a line, over the text below it.
    fn suggest_layer(&self, f: AddressField, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.suggest_for != Some(f) || self.suggestions.is_empty() {
            return None;
        }
        Some(
            div().relative().h(px(0.)).ml(px(BOOK_W + 12.)).child(
                gpui::deferred(
                    gpui::anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(self.suggestion_list(p, cx)),
                )
                .with_priority(1),
            ),
        )
    }

    /// The big Send at the left: the icon over the word, like outlook. The arrow at
    /// the bottom has send later.
    fn big_send(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        // only a send that runs greys it out, a save (also a hanging one) never.
        // waiting for the files of the original counts as sending too: before you
        // clicked Send and saw nothing happen for half a minute
        let waits = self.send_waiting();
        let busy = self.sending || waits;
        let hover = p.selected;
        let tip = SharedString::from(match self.send_at {
            Some(t) => format!("Sends at {}", crate::mailbox_ui::format_local(t)),
            None => "Send".to_owned(),
        });
        let later = self.send_at.is_some();
        // the big button is 60 px, only a short form of the time fits next to the clock
        let when = self
            .send_at
            .map(|t| super::bar::short_send_time(t, chrono::Utc::now().timestamp()));
        div()
            .relative()
            .flex_none()
            .w(crate::theme::spx(SEND_W))
            .h(crate::theme::spx(SEND_H))
            .child(
                v_flex()
                    .id("send-big")
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .border_1()
                    .border_color(p.border)
                    .rounded_sm()
                    .bg(p.surface)
                    .text_sm()
                    .when(!busy, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
                    .when(busy, |d| d.text_color(p.accent))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(match when {
                        // the same plane as always, it breathes while it goes: a wheel of
                        // a other size made the button jump and looked out of place
                        _ if busy => sending_plane(),
                        Some(w) => h_flex()
                            .gap_0p5()
                            .items_center()
                            .text_color(p.accent)
                            .child(div().text_size(crate::theme::spx(16.)).child(IconName::Clock))
                            .child(div().text_xs().child(w))
                            .into_any_element(),
                        None => div()
                            .text_size(crate::theme::spx(20.))
                            .child(IconName::Send)
                            .into_any_element(),
                    })
                    // "Sending…" did not fit in the 60 px
                    .child(if busy { "Sending" } else { "Send" })
                    .on_click(cx.listener(move |v, _, window, cx| {
                        if !v.sending && !v.send_waiting() {
                            v.send(window, cx);
                        }
                    })),
            )
            .when(!busy, |d| d.child(
                div().absolute().bottom(px(1.)).right(px(1.)).child(
                    Button::new("send-later")
                        .icon(IconName::ChevronDown)
                        .xsmall()
                        .ghost()
                        .tab_stop(false)
                        .tooltip("Send later")
                        // above: below it covered the first item of the menu
                        .tooltip_placement(gpui_kit::component::Placement::Top)
                        .dropdown_menu(move |menu, _, _| {
                            super::bar::send_later_menu(menu, &this, later)
                        }),
                ),
            ))
            .into_any_element()
    }

    /// Send at the left, To / Cc / Bcc, reply to and the subject at the right of it,
    /// like outlook.
    pub(super) fn address_block(
        &self,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // the Cc line is always there like in outlook, Bcc when asked or filled
        let bcc_on = self.show_bcc || !self.recips.bcc.is_empty();
        let mut col = v_flex().flex_1().min_w_0();
        for f in FIELDS {
            if f == AddressField::Bcc && !bcc_on {
                continue;
            }
            col = col
                .child(self.recip_line(f, p, window, cx))
                .children(self.suggest_layer(f, p, cx));
        }
        if self.show_reply_to {
            col = col.child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .py(px(3.))
                    .child(
                        div()
                            .w(crate::theme::spx(BOOK_W))
                            .flex_none()
                            .text_sm()
                            .text_color(p.muted)
                            .text_center()
                            .child("Reply to"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .relative()
                            .border_b_1()
                            .border_color(p.border)
                            .children(focus_rule(has_focus(&self.reply_to, window, cx), px(0.), p))
                            .child(Input::new(&self.reply_to).appearance(false).small()),
                    ),
            );
        }
        col = col.children(self.smime_chips(p, cx));
        col = col.child(self.subject_line(p, window, cx));
        v_flex()
            .children(self.hours_bar(p, cx))
            .child(
                h_flex()
                    .px_4()
                    .pt(px(4.))
                    .items_start()
                    .gap_3()
                    .child(div().pt(px(LINE_PAD)).child(self.big_send(p, cx)))
                    .child(col),
            )
            .child(div().mx_4().mt(px(RULE_GAP)).border_b_1().border_color(p.border))
    }

    /// "Subject" as a plain label under the buttons, then the subject itself.
    fn subject_line(&self, p: &Palette, window: &Window, cx: &gpui::App) -> Div {
        h_flex()
            .items_center()
            .gap_3()
            .py(px(SUBJECT_PAD))
            .child(
                div()
                    .w(crate::theme::spx(BOOK_W))
                    .flex_none()
                    .text_sm()
                    .text_color(p.muted)
                    .text_center()
                    .child("Subject"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .children(focus_rule(
                        has_focus(&self.subject, window, cx),
                        px(-(SUBJECT_PAD + RULE_GAP)),
                        p,
                    ))
                    .text_size(crate::theme::spx(TOKEN_TEXT))
                    .child(Input::new(&self.subject).appearance(false).small()),
            )
            .children(
                self.status
                    .clone()
                    .filter(|_| self.error.is_none())
                    .map(|s| {
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.muted)
                            .child(SharedString::from(s))
                    }),
            )
    }
}

/// The space above and under the subject, and from there to the rule under the block.
const SUBJECT_PAD: f32 = 4.;
const RULE_GAP: f32 = 2.;

/// Does the cursor stand in this field now.
fn has_focus(input: &Entity<InputState>, window: &Window, cx: &gpui::App) -> bool {
    input.focus_handle(cx).is_focused(window)
}

/// The line in the theme color under the field you type in, like outlook. It lies
/// against the grey rule, so nothing moves when the focus goes to an other field. Not
/// on top of it: a border gets painted after the children and would hide a part.
/// `bottom` is how far that rule is from the field.
fn focus_rule(on: bool, bottom: gpui::Pixels, p: &Palette) -> Option<Div> {
    on.then(|| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(bottom)
            .h(px(2.))
            .bg(p.accent)
    })
}

/// The send icon that fades in and out while the mail goes out.
fn sending_plane() -> AnyElement {
    use gpui::{Animation, AnimationExt as _};
    div()
        .text_size(crate::theme::spx(20.))
        .child(IconName::Send)
        .with_animation(
            "send-busy",
            Animation::new(std::time::Duration::from_millis(1200))
                .repeat()
                .with_easing(gpui::pulsating_between(0.35, 1.0))
                .with_max_fps(30.),
            |d, a| d.opacity(a),
        )
        .into_any_element()
}

#[cfg(test)]
mod send_size_tests {
    use super::*;

    #[test]
    fn send_spans_to_and_cc_exactly() {
        // To line: pad, field and rule, pad; then the Cc button
        assert_eq!(SEND_H, 3. + 31. + 3. + 30.);
    }
}
