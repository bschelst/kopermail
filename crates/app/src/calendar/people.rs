// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "People" in the event form, like the To line of a mail: the attendees as tokens
//! (circle, name underlined, ;) that wrap, typing after them, and the suggestions with
//! avatar, name and address: the own cache at once, the address book after a pause.

use lang::tr;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::input::{self as kinput, Input};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::compose::recip_field::person_row;
use crate::compose::recips::{self, address_of, is_valid, shown_name};
use crate::compose::{SUGGESTIONS, last_token, merge_found, suggest_token};
use crate::state::Shell;
use crate::theme::Palette;

/// wait for the typing to stop, not one request per key
const PAUSE: std::time::Duration = std::time::Duration::from_millis(300);
const LINE_H: f32 = 22.;
/// the field grows to this many lines, then scrolls
const MAX_LINES: f32 = 4.;
const LIST_ROW_H: f32 = 48.;
const LIST_ROWS: f32 = 5.;

/// The tokens and what is typed after them, as text for `split_addresses`: the same
/// list as when it all stood in one line.
pub(super) fn people_text(attendees: &[String], typed: &str) -> String {
    let mut parts: Vec<&str> = attendees.iter().map(String::as_str).collect();
    if !typed.trim().is_empty() {
        parts.push(typed);
    }
    parts.join("; ")
}

/// Typed or pasted text to tokens, no person twice. Gives how many came in.
fn add_people(list: &mut Vec<String>, text: &str) -> usize {
    let mut n = 0;
    for e in mail::split_addresses(&text.replace(['\n', '\r'], ";")) {
        let key = recips::key_of(&e);
        if !list.iter().any(|x| recips::key_of(x) == key) {
            list.push(e);
            n += 1;
        }
    }
    n
}

impl Shell {
    pub(super) fn cal_people_suggest(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // the own contacts help too, ask them once
        if !self.people.loaded && !self.people.loading {
            self.load_people(cx);
        }
        let Some(f) = self.cal.form.as_mut() else {
            return;
        };
        f.lookup = None;
        f.sugg_sel = 0;
        let Some(token) = suggest_token(text) else {
            f.suggestions.clear();
            return;
        };
        f.suggestions = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.suggest_addresses(&token, SUGGESTIONS).ok())
            .unwrap_or_default();
        let mine = crate::compose::contact_matches(&self.people.list, &token);
        merge_found(&mut f.suggestions, mine);
        merge_found(&mut f.suggestions, crate::compose::demo_matches(self.demo, &token));
        let (Some(h), false) = (self.handle.clone(), self.demo) else {
            return;
        };
        let rt = self.rt.clone();
        f.lookup = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let q = token.clone();
            let task =
                rt.spawn(async move { mail::people::search_people(&h, &q, SUGGESTIONS).await });
            let found = match task.await {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    tracing::debug!("address book: {e:#}");
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update_in(cx, |s, _, cx| {
                let Some(f) = s.cal.form.as_mut() else {
                    return;
                };
                // typed on in the mean time, these are for an old text
                if last_token(f.people.read(cx).value().as_ref()) != token {
                    return;
                }
                merge_found(&mut f.suggestions, found);
                cx.notify();
            });
        }));
    }

    pub(super) fn cal_people_clear(&mut self) {
        if let Some(f) = self.cal.form.as_mut() {
            f.lookup = None;
            f.suggestions.clear();
            f.sugg_sel = 0;
        }
    }

    /// The part before the last ; (or , after an address) becomes tokens, the rest
    /// stays typed. Gives what stays.
    pub(super) fn cal_people_take(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let (done, rest) = recips::split_finished(text);
        if rest.len() == text.len() {
            return text.to_owned();
        }
        let Some(f) = self.cal.form.as_mut() else {
            return text.to_owned();
        };
        add_people(&mut f.attendees, done);
        let rest = rest.trim_start().to_owned();
        let keep = rest.clone();
        let input = f.people.clone();
        input.update(cx, |s, cx| s.set_value(keep, window, cx));
        rest
    }

    /// Enter: the lit suggestion, else the typed text as a token.
    pub(super) fn cal_people_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.cal.form.as_ref() else {
            return;
        };
        let text = f.people.read(cx).value().to_string();
        if let Some(pick) = f.suggestions.get(f.sugg_sel).cloned() {
            self.cal_people_pick(&pick, window, cx);
            return;
        }
        if text.trim().is_empty() {
            return;
        }
        if let Some(f) = self.cal.form.as_mut() {
            add_people(&mut f.attendees, &text);
            let input = f.people.clone();
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.cal_people_clear();
        cx.notify();
    }

    /// The picked one is a token, the typed part goes.
    fn cal_people_pick(&mut self, pick: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.cal.form.as_mut() else {
            return;
        };
        add_people(&mut f.attendees, pick);
        let people = f.people.clone();
        people.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.cal_people_clear();
        cx.notify();
    }

    fn cal_people_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(f) = self.cal.form.as_mut()
            && i < f.attendees.len()
        {
            f.attendees.remove(i);
            cx.notify();
        }
    }

    /// Backspace in an empty input takes the last token.
    fn cal_people_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.cal.form.as_ref() else {
            return false;
        };
        if !f.people.read(cx).value().is_empty() || f.attendees.is_empty() {
            return false;
        }
        let last = f.attendees.len() - 1;
        self.cal_people_remove(last, cx);
        true
    }

    /// Up and down in the suggestions. True when they are open.
    fn cal_people_step(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.cal.form.as_mut() else {
            return false;
        };
        let n = f.suggestions.len();
        if n == 0 {
            return false;
        }
        f.sugg_sel = if down {
            (f.sugg_sel + 1) % n
        } else {
            (f.sugg_sel + n - 1) % n
        };
        cx.notify();
        true
    }

    fn cal_people_token(
        &self,
        i: usize,
        entry: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let valid = is_valid(entry);
        let tip = SharedString::from(if valid {
            entry.trim().to_owned()
        } else {
            tr!("Not a valid address: {entry}", entry = entry.trim())
        });
        let addr = address_of(entry);
        let this = cx.entity().downgrade();
        let danger = p.danger;
        h_flex()
            .id(("ev-tok", i))
            .min_w_0()
            .max_w_full()
            .items_center()
            .gap(px(4.))
            .h(crate::theme::spx(LINE_H))
            .mr(px(3.))
            .text_sm()
            .cursor_pointer()
            .child(
                h_flex()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .underline()
                            .when(!valid, |d| d.text_color(danger))
                            .child(SharedString::from(shown_name(entry))),
                    )
                    .child(";"),
            )
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .context_menu(move |menu, _, _| {
                let rm = this.clone();
                let copy = addr.clone();
                menu.item(PopupMenuItem::new(tr!("Copy address")).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()));
                }))
                .item(PopupMenuItem::new(tr!("Remove")).on_click(move |_, _, cx| {
                    let _ = rm.update(cx, |s, cx| s.cal_people_remove(i, cx));
                }))
            })
            .into_any_element()
    }

    /// The People field: tokens, the input after them, the suggestions under it.
    pub(super) fn cal_people_field(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = self.cal.form.as_ref() else {
            return div().into_any_element();
        };
        let input = f.people.clone();
        let focus = input.clone();
        let mut wrap = div()
            .id("ev-people")
            .flex()
            .flex_wrap()
            .items_center()
            .w_full()
            // as high as the other fields, the text where theirs starts
            .min_h(crate::theme::spx(LINE_H + 4.))
            .max_h(crate::theme::spx(LINE_H * MAX_LINES + 4.))
            .overflow_y_scroll()
            .px(px(1.))
            .py(px(1.))
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .bg(p.bg);
        for (i, e) in f.attendees.iter().enumerate() {
            wrap = wrap.child(self.cal_people_token(i, e, p, cx));
        }
        let wrap = wrap
            .child(
                div()
                    .flex_1()
                    .min_w(px(100.))
                    .h(crate::theme::spx(LINE_H))
                    .flex()
                    .items_center()
                    .child(Input::new(&input).appearance(false).small()),
            )
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                focus.update(cx, |s, cx| s.focus(window, cx));
            })
            .capture_action(cx.listener(|s, _: &kinput::Backspace, _, cx| {
                if s.cal_people_back(cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|s, _: &kinput::MoveDown, _, cx| {
                if s.cal_people_step(true, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|s, _: &kinput::MoveUp, _, cx| {
                if s.cal_people_step(false, cx) {
                    cx.stop_propagation();
                }
            }));
        // the list opens above the field: it sits low in the form, under it there is
        // no room and the list would cover the tokens
        v_flex()
            .children(self.cal_people_list(p, cx))
            .child(wrap)
            .into_any_element()
    }

    /// The suggestions over the form, above the field, None when there are none.
    fn cal_people_list(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self
            .cal
            .form
            .as_ref()
            .filter(|f| !f.suggestions.is_empty())?;
        let mut rows = v_flex()
            .id("ev-suggestions")
            .max_h(px(LIST_ROW_H * LIST_ROWS))
            .overflow_y_scroll();
        for (i, s) in f.suggestions.iter().enumerate() {
            let pick = s.clone();
            let addr = address_of(s);
            rows = rows.child(
                div()
                    .id(("ev-suggestion", i))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.cal_people_pick(&pick, window, cx);
                        }),
                    )
                    .child(person_row(
                        &shown_name(s),
                        &addr,
                        self.photos.get(&addr),
                        self.scale,
                        i == f.sugg_sel,
                        p,
                    )),
            );
        }
        let mut bg = p.raised;
        bg.a = 1.;
        let n = f.suggestions.len();
        let list = v_flex()
            .occlude()
            .w(px(300.))
            .bg(bg)
            .text_color(p.text)
            .border_1()
            .border_color(p.border)
            .shadow_md()
            .child(rows)
            .child(
                div()
                    .px_1()
                    .py(px(2.))
                    .border_t_1()
                    .border_color(p.border)
                    .text_xs()
                    .child(tr!("Top {n} results.", n = n)),
            );
        Some(
            div()
                .relative()
                .h(px(0.))
                .child(
                    gpui::deferred(
                        gpui::anchored()
                            .anchor(gpui::Anchor::BottomLeft)
                            .child(list),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }
}

impl Shell {
    /// A new meeting with this person already invited, from the People page.
    pub(crate) fn new_meeting_with(&mut self, address: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_calendar(cx);
        self.new_event_at(None, None, window, cx);
        if let Some(f) = self.cal.form.as_mut()
            && !address.trim().is_empty()
        {
            f.attendees = vec![address];
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_give_the_same_attendees() {
        let typed = "Doe, John <j@x.com>; ann@x.com; bob@x.com";
        let mut l = Vec::new();
        assert_eq!(add_people(&mut l, typed), 3);
        assert_eq!(add_people(&mut l, "ANN@x.com"), 0);
        assert_eq!(
            mail::split_addresses(&people_text(&l, "")),
            mail::split_addresses(typed)
        );
        let with = people_text(&l, "z@x.com");
        assert_eq!(mail::split_addresses(&with).len(), 4);
        assert_eq!(people_text(&[], "  "), "");
    }
}
