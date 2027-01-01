// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! @mentions in the text, like outlook: "@" at the start of a word opens a list of
//! people under the cursor (the recipients first, then contacts, recent addresses and
//! the directory). A pick puts the name in as a mailto link and the person on To.

use lang::{tr, trn};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::v_flex;
use richtext::Pos;

use super::recips::{self, address_of, is_valid, shown_name};
use super::{ComposeView, cached_suggestions, server_suggestions};
use crate::theme::Palette;

/// like outlook: the top 30, the list scrolls
pub(crate) const MAX_HITS: usize = 30;
const LIST_W: f32 = 300.;
const ROW_H: f32 = 48.;
const ROWS_SHOWN: f32 = 5.;

pub(crate) struct MentionUi {
    /// from the @ to the cursor, and the text after the @
    pub token: (Pos, Pos, String),
    /// "Name <address>", best first
    pub hits: Vec<String>,
    pub sel: usize,
    pub scroll: gpui::ScrollHandle,
    /// where the caret was last drawn, the layout is gone for a frame after a key
    at: std::cell::Cell<Option<(gpui::Point<gpui::Pixels>, gpui::Pixels)>>,
    _lookup: Option<gpui::Task<()>>,
}

/// The query in the name or the address, recipients first, no person twice, at most
/// MAX_HITS. Only real addresses: a mention is a mailto link.
pub(crate) fn mention_hits(query: &str, recipients: &[String], others: &[String]) -> Vec<String> {
    let q = query.trim().to_lowercase();
    let mut seen = std::collections::HashSet::new();
    recipients
        .iter()
        .chain(others)
        .filter(|e| is_valid(e))
        .filter(|e| {
            q.is_empty()
                || shown_name(e).to_lowercase().contains(&q)
                || address_of(e).to_lowercase().contains(&q)
        })
        .filter(|e| seen.insert(recips::key_of(e)))
        .take(MAX_HITS)
        .cloned()
        .collect()
}

impl ComposeView {
    /// After every change of the text: an @word before the cursor opens or narrows the
    /// list, anything else closes it.
    pub(super) fn follow_mention(&mut self, cx: &mut Context<Self>) {
        let Some((a, b, query)) = self.editor.read(cx).typed_mention() else {
            if self.mention.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self
            .mention
            .as_ref()
            .is_some_and(|m| m.token.2 == query && m.token.0 == a)
        {
            return;
        }
        let recipients: Vec<String> = self.recips.all().cloned().collect();
        let mut others = self.address_book(cx);
        if query.chars().count() >= 2 {
            others.extend(cached_suggestions(&self.store, &query));
        }
        let hits = mention_hits(&query, &recipients, &others);
        let lookup = self.mention_lookup(&query, cx);
        let scroll = self
            .mention
            .take()
            .map(|m| m.scroll)
            .unwrap_or_default();
        self.mention = Some(MentionUi {
            token: (a, b, query),
            hits,
            sel: 0,
            scroll,
            at: std::cell::Cell::new(None),
            _lookup: lookup,
        });
        cx.notify();
    }

    /// The directory a moment later on top of what we have.
    fn mention_lookup(&self, query: &str, cx: &mut Context<Self>) -> Option<gpui::Task<()>> {
        if query.chars().count() < 2 || self.demo {
            return None;
        }
        let h = self.handle.clone()?;
        let rt = self.rt.clone();
        let q = query.to_owned();
        Some(cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            let Some(found) = server_suggestions(timer, rt, h, q.clone()).await else {
                return;
            };
            let _ = this.update(cx, |v, cx| {
                let Some(m) = v.mention.as_mut() else {
                    return;
                };
                if m.token.2 != q {
                    return;
                }
                m.hits = mention_hits(&q, &m.hits, &found);
                cx.notify();
            });
        }))
    }

    /// Up, down, Enter or Tab while the list is open. True when the key went there.
    pub(super) fn mention_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.mention.as_mut() else {
            return false;
        };
        let n = m.hits.len();
        if n == 0 {
            return false;
        }
        match key {
            "down" | "up" => {
                m.sel = if key == "down" {
                    (m.sel + 1) % n
                } else {
                    (m.sel + n - 1) % n
                };
                m.scroll.scroll_to_item(m.sel);
                cx.notify();
            }
            "enter" | "tab" => {
                let sel = m.sel;
                self.pick_mention(sel, cx);
            }
            "escape" => {
                self.mention = None;
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    /// The name goes in as a link, the person goes to To (out of Cc and Bcc).
    pub(super) fn pick_mention(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(m) = self.mention.take() else {
            return;
        };
        let Some(entry) = m.hits.get(i).cloned() else {
            return;
        };
        let (a, b, query) = m.token;
        let name = shown_name(&entry);
        let url = format!("mailto:{}", address_of(&entry));
        let was = format!("@{query}");
        let done = self
            .editor
            .update(cx, |e, cx| e.insert_mention(a, b, &was, &name, &url, cx));
        if done {
            self.recips.mention(&entry);
            self.recipients_changed(cx);
        }
        cx.notify();
    }

    /// The list under the cursor, None when closed or empty.
    pub(super) fn mention_layer(
        &self,
        p: &Palette,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let m = self.mention.as_ref().filter(|m| !m.hits.is_empty())?;
        let now = self.editor.read(cx).caret_point();
        if now.is_none() {
            // the text is laid out at its paint: draw again after it
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let (pt, h) = now.or(m.at.get())?;
        m.at.set(Some((pt, h)));
        let mut rows = v_flex()
            .id("mention-rows")
            .max_h(px(ROW_H * ROWS_SHOWN))
            .overflow_y_scroll()
            .track_scroll(&m.scroll);
        for (i, e) in m.hits.iter().enumerate() {
            let name = shown_name(e);
            let addr = address_of(e);
            let photo = self.photo_of(&addr, cx);
            rows = rows.child(
                div()
                    .id(("mention", i))
                    .cursor_pointer()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.pick_mention(i, cx);
                        }),
                    )
                    .child(super::recip_field::person_row(
                        &name,
                        &addr,
                        photo,
                        self.scale,
                        i == m.sel,
                        p,
                    )),
            );
        }
        let mut bg = p.raised;
        bg.a = 1.;
        let list = v_flex()
            .occlude()
            .w(crate::theme::spx(LIST_W))
            .bg(bg)
            .text_color(p.text)
            .border_1()
            .border_color(p.border)
            .shadow_md()
            // a scrollbar like outlook, the list scrolls with the keys too. Always
            // shown: on hover only nobody saw there was more under the 5 rows
            .child(
                div().relative().child(rows).when(m.hits.len() > ROWS_SHOWN as usize, |d| {
                    d.child(
                        div().absolute().inset_0().child(
                            Scrollbar::vertical(&m.scroll)
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                    )
                }),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.muted)
                    .child(hits_line(m.hits.len())),
            );
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(gpui::point(pt.x, pt.y + h))
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

/// the line under the @ list, "Top 1 results." read wrong
fn hits_line(n: usize) -> String {
    match n {
        n if n >= MAX_HITS => tr!("Top {max} results", max = MAX_HITS),
        n => trn!(n, "{n} result", "{n} results"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(l: &[&str]) -> Vec<String> {
        l.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn recipients_first_no_doubles() {
        let rec = s(&["Ann Lee <ann@x.com>", "bob@x.com"]);
        let other = s(&["Ann <ANN@x.com>", "Carl <carl@x.com>", "not an address"]);
        let hits = mention_hits("", &rec, &other);
        assert_eq!(hits, s(&["Ann Lee <ann@x.com>", "bob@x.com", "Carl <carl@x.com>"]));
        assert_eq!(mention_hits("car", &rec, &other), s(&["Carl <carl@x.com>"]));
        assert_eq!(mention_hits("LEE", &rec, &other), s(&["Ann Lee <ann@x.com>"]));
    }

    #[test]
    fn at_most_thirty() {
        let many: Vec<String> = (0..50).map(|i| format!("P{i} <p{i}@x.com>")).collect();
        assert_eq!(mention_hits("", &[], &many).len(), MAX_HITS);
    }
}
