// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Emoji button of the ribbon: a picker with a search on the english names, the
//! groups of unicode, and the ones used last on top. A click puts it at the cursor.

use lang::tr;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::ComposeView;
use crate::ribbon;

/// emoji per row in the picker
const PER_ROW: usize = 9;
const CELL: f32 = 34.;
/// most search hits drawn, a one letter search matches a lot
const MAX_HITS: usize = 270;

/// The groups in the order of the picker, with a short name for the tooltip.
pub(super) fn groups() -> Vec<(emojis::Group, &'static str)> {
    use emojis::Group as G;
    vec![
        (G::SmileysAndEmotion, tr!("Smileys")),
        (G::PeopleAndBody, tr!("People")),
        (G::AnimalsAndNature, tr!("Animals and nature")),
        (G::FoodAndDrink, tr!("Food and drink")),
        (G::TravelAndPlaces, tr!("Travel and places")),
        (G::Activities, tr!("Activities")),
        (G::Objects, tr!("Objects")),
        (G::Symbols, tr!("Symbols")),
        (G::Flags, tr!("Flags")),
    ]
}

/// Emoji whose name or shortcode has every word of `query`. Empty query: nothing.
pub(super) fn search(query: &str) -> Vec<&'static str> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| w.trim_matches(':').to_lowercase())
        .filter(|w| !w.is_empty())
        .take(6)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    emojis::iter()
        .filter(|e| drawable(e))
        .filter(|e| {
            let name = e.name().to_lowercase();
            words.iter().all(|w| {
                name.split([' ', '-', ':']).any(|n| n.starts_with(w.as_str()))
                    || e.shortcodes().any(|s| s.contains(w.as_str()))
            })
        })
        .map(|e| e.as_str())
        .take(MAX_HITS)
        .collect()
}

/// Newer emoji than unicode 13.1 are not in the colour emoji font of most linux
/// systems yet, they showed as a box with a question mark in the picker.
fn drawable(e: &emojis::Emoji) -> bool {
    e.unicode_version() <= emojis::UnicodeVersion::new(13, 1)
}

/// The emoji of one group, made once: a picker open walked all of unicode before.
fn of_group(g: emojis::Group) -> &'static [&'static str] {
    static ALL: std::sync::OnceLock<Vec<Vec<&'static str>>> = std::sync::OnceLock::new();
    let all = ALL.get_or_init(|| {
        groups()
            .into_iter()
            .map(|(g, _)| g.emojis().filter(|e| drawable(e)).map(|e| e.as_str()).collect())
            .collect()
    });
    groups()
        .iter()
        .position(|(x, _)| *x == g)
        .and_then(|i| all.get(i))
        .map_or(&[], Vec::as_slice)
}

/// One line of the picker: a title or up to PER_ROW emoji (with the id of the first).
/// All as high as a cell, so the list only builds the lines that are on screen.
#[derive(Clone)]
pub(super) enum PickLine {
    Title(SharedString),
    Emoji(usize, Vec<&'static str>),
}

/// What the lines were made for: the search, the open group and the recent ones.
pub(super) type PickKey = (String, emojis::Group, Vec<String>, &'static str);

fn push_lines(out: &mut Vec<PickLine>, list: &[&'static str], base: usize) {
    for (r, row) in list.chunks(PER_ROW).enumerate() {
        out.push(PickLine::Emoji(base + r * PER_ROW, row.to_vec()));
    }
}

/// The lines for a search, or for the recent ones and the open group.
fn pick_lines(query: &str, group: emojis::Group, recent: &[String]) -> Vec<PickLine> {
    let mut out = Vec::new();
    let title = |t: String| PickLine::Title(t.into());
    if !query.trim().is_empty() {
        let hits = search(query);
        if hits.is_empty() {
            out.push(title(tr!("Nothing found for \"{query}\"", query = query.trim())));
            return out;
        }
        out.push(title(if hits.len() >= MAX_HITS {
            tr!("First {max} found, type more to narrow it", max = MAX_HITS)
        } else {
            tr!("{n} found", n = hits.len())
        }));
        push_lines(&mut out, &hits, 0);
        return out;
    }
    let recent: Vec<&'static str> = recent
        .iter()
        .filter_map(|e| emojis::get(e).map(|x| x.as_str()))
        .collect();
    if !recent.is_empty() {
        out.push(title(tr!("Recently used").into()));
        push_lines(&mut out, &recent, 10_000);
    }
    let label = groups()
        .into_iter()
        .find(|(g, _)| *g == group)
        .map(|(_, l)| l)
        .unwrap_or(tr!("Smileys"));
    out.push(title(label.into()));
    push_lines(&mut out, of_group(group), 20_000);
    out
}

/// One emoji in the grid, a click puts it at the cursor.
fn cell(
    view: &gpui::WeakEntity<ComposeView>,
    i: usize,
    e: &'static str,
    hover: gpui::Hsla,
) -> AnyElement {
    let view = view.clone();
    div()
        .id(("emoji", i))
        .size(px(CELL))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .text_size(px(20.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(name_of(e)).build(window, cx)
        })
        // hands and people in the skin tone of the settings, shown and put in alike
        .on_click(move |_, window, cx| {
            let e = crate::emoji_look::toned(e, crate::emoji_look::tone());
            let _ = view.update(cx, |v, cx| v.put_emoji(e, window, cx));
        })
        .child(SharedString::new_static(crate::emoji_look::toned(e, crate::emoji_look::tone())))
        .into_any_element()
}

/// The family the mail text is drawn with, looked up once. The picker uses it too:
/// with it the system fallback finds the colour emoji font, as in the text itself.
/// With the ui font a text font with grey smileys (dejavu) won, and naming the emoji
/// font itself drew empty boxes.
/// The fonts the editor found at its first paint are used: asking the system for all
/// its fonts again took most of the first open of the picker.
fn text_family(known: Option<SharedString>, window: &gpui::Window) -> SharedString {
    TEXT_FAMILY
        .get_or_init(|| {
            known.map(|k| k.to_string()).unwrap_or_else(|| {
                crate::editor::layout::Fonts::new(window).resolve(None).to_string()
            })
        })
        .clone()
        .into()
}

/// The mail text family once the picker or editor looked it up, for other emoji
/// text (the skin tone buttons in settings).
pub(crate) fn known_text_family() -> Option<SharedString> {
    TEXT_FAMILY.get().map(|f| f.clone().into())
}

static TEXT_FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The name of an emoji for its tooltip.
fn name_of(e: &str) -> String {
    emojis::get(e).map(|x| x.name().to_owned()).unwrap_or_default()
}

impl ComposeView {
    /// Put `emoji` at the cursor and keep it in the recent ones.
    pub(super) fn put_emoji(&mut self, emoji: &str, window: &mut gpui::Window, cx: &mut Context<Self>) {
        // in the subject or a To line when that had the cursor before the picker
        if !self.insert_at_focus(emoji, Some(window), cx) {
            self.editor.update(cx, |e, cx| e.insert_text(emoji, cx));
            let f = self.editor.read(cx).focus.clone();
            window.focus(&f, cx);
        }
        let mut m = settings::Mail {
            emoji_recent: std::mem::take(&mut self.emoji_recent),
            ..Default::default()
        };
        m.push_recent_emoji(emoji);
        self.emoji_recent = m.emoji_recent;
        let keep = self.emoji_recent.clone();
        // later, the shell may be busy drawing this tab
        if let Some(shell) = self.shell.upgrade() {
            cx.defer(move |cx| {
                shell.update(cx, |s, cx| {
                    s.update_settings(|st| st.mail.emoji_recent = keep, cx)
                })
            });
        }
        cx.notify();
    }

    /// The lines of the picker now, made again only when the search, the group or the
    /// recent ones changed.
    fn emoji_lines(&mut self, cx: &mut Context<Self>) -> std::rc::Rc<Vec<PickLine>> {
        let key: PickKey = (
            self.emoji_search.read(cx).value().to_string(),
            self.emoji_group,
            self.emoji_recent.clone(),
            // the titles in there are in the language of the app
            lang::current(),
        );
        if let Some((k, lines)) = &self.emoji_lines
            && *k == key
        {
            return lines.clone();
        }
        let lines = std::rc::Rc::new(pick_lines(&key.0, key.1, &key.2));
        self.emoji_lines = Some((key, lines.clone()));
        lines
    }

    /// The grid as a list that only builds the lines on screen.
    fn emoji_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette(cx);
        let lines = self.emoji_lines(cx);
        let view = cx.entity().downgrade();
        let (hover, muted) = (p.raised, p.muted);
        let list = gpui::uniform_list("emoji-list", lines.len(), move |range, _, _| {
            range
                .filter_map(|i| lines.get(i))
                .map(|l| match l {
                    PickLine::Title(t) => div()
                        .h(px(CELL))
                        .flex()
                        .items_end()
                        .pb_0p5()
                        .text_xs()
                        .text_color(muted)
                        .child(t.clone())
                        .into_any_element(),
                    PickLine::Emoji(base, row) => h_flex()
                        .h(px(CELL))
                        .children(
                            row.iter()
                                .enumerate()
                                .map(|(c, e)| cell(&view, base + c, e, hover)),
                        )
                        .into_any_element(),
                })
                .collect()
        })
        .track_scroll(&self.emoji_scroll)
        .h(px(300.));
        div()
            .relative()
            .child(list)
            .vertical_scrollbar(&self.emoji_scroll)
            .into_any_element()
    }

    /// The emoji a first open of the picker shows, drawn once unseen a moment after
    /// the window opened: their pictures are made then and the picker opens at once.
    /// Most of a cold open went to making those pictures (the colour emoji font).
    pub(super) fn emoji_warm_layer(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.emoji_warm != 1 {
            return None;
        }
        let known = {
            let c = self.editor.read(cx).cache.borrow();
            c.fonts.as_ref().map(|f| f.resolve(None))
        };
        let family = text_family(known, window);
        let first: Vec<&'static str> = self
            .emoji_recent
            .iter()
            .filter_map(|e| emojis::get(e).map(|x| x.as_str()))
            .chain(of_group(emojis::Group::SmileysAndEmotion).iter().copied())
            .take(PER_ROW * 10)
            .collect();
        let faces: Vec<&'static str> = groups()
            .into_iter()
            .filter_map(|(g, _)| g.emojis().next().map(|e| e.as_str()))
            .collect();
        cx.on_next_frame(window, |v, _, cx| {
            v.emoji_warm = 2;
            cx.notify();
        });
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(CELL * PER_ROW as f32))
                // drawn, but not to be seen
                .opacity(0.01)
                .font_family(family)
                .child(
                    h_flex()
                        .text_size(px(18.))
                        .children(faces.into_iter().map(SharedString::new_static)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .text_size(px(20.))
                        .children(first.into_iter().map(SharedString::new_static)),
                )
                .into_any_element(),
        )
    }

    /// The group tabs: the first emoji of each group, the open one underlined.
    fn emoji_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = crate::theme::palette(cx);
        let mut row = h_flex().gap_0p5().border_b_1().border_color(p.border);
        for (i, (g, label)) in groups().into_iter().enumerate() {
            let face = g.emojis().next().map(|e| e.as_str()).unwrap_or("?");
            let on = g == self.emoji_group;
            let raised = p.raised;
            let view = cx.entity().downgrade();
            row = row.child(
                div()
                    .id(("emoji-group", i))
                    .size(px(CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(18.))
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if on { p.accent } else { gpui::transparent_black() })
                    .hover(move |s| s.bg(raised))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx))
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |v, cx| {
                            v.emoji_group = g;
                            v.emoji_scroll
                                .scroll_to_item(0, gpui::ScrollStrategy::Top);
                            // a group click shows the group, not the old search
                            v.emoji_search.update(cx, |s, cx| s.set_value("", window, cx));
                            cx.notify();
                        });
                    })
                    .child(SharedString::new_static(face)),
            );
        }
        row
    }

    pub(super) fn emoji_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        Popover::new("rb-emoji-pop")
            .trigger(
                ribbon::sized("rb-emoji", IconName::FaceSlightlySmiling, tr!("Emoji"), true)
                    .tooltip(tr!("Insert an emoji"))
                    .dropdown_caret(true),
            )
            .content(move |_, window, cx| {
                let Some(v) = view.upgrade() else {
                    return div().into_any_element();
                };
                // how long a picker frame takes, built and drawn
                let t0 = std::time::Instant::now();
                window.on_next_frame(move |_, _| {
                    tracing::debug!("emoji picker frame: {} ms", t0.elapsed().as_millis());
                });
                let known = {
                    let ed = v.read(cx).editor.read(cx);
                    let c = ed.cache.borrow();
                    c.fonts.as_ref().map(|f| f.resolve(None))
                };
                // the text family on purpose, naming the emoji font drew boxes (see
                // text_family). The colour comes from the emoji font set at start
                let family = text_family(known, window);
                let t_font = t0.elapsed().as_millis();
                let search = v.read(cx).emoji_search.clone();
                let el = v.update(cx, |v, cx| {
                    let tabs = v.emoji_tabs(cx);
                    let grid = v.emoji_list(cx);
                    v_flex()
                        .w(px(CELL * PER_ROW as f32 + 24.))
                        .gap_1()
                        .p_1()
                        .child(Input::new(&search).small())
                        .child(tabs.font_family(family.clone()))
                        .child(
                            // colour emoji, not the black and white smileys of a text font
                            div().font_family(family.clone()).child(grid),
                        )
                        .into_any_element()
                });
                tracing::debug!(
                    "emoji picker built: font {t_font} ms, all {} ms",
                    t0.elapsed().as_millis()
                );
                el
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_by_name_and_shortcode() {
        let hits = search("thumbs up");
        assert!(hits.contains(&"\u{1F44D}"));
        let hits = search("heart");
        assert!(hits.contains(&"\u{2764}\u{FE0F}"));
        let hits = search(":smile:");
        assert!(!hits.is_empty());
        assert!(search("   ").is_empty());
        assert!(search("zzqqxx").is_empty());
    }

    #[test]
    fn a_short_search_is_capped() {
        assert!(search("a").len() <= MAX_HITS);
    }

    #[test]
    fn every_group_has_emoji() {
        for (g, _) in groups() {
            assert!(!of_group(g).is_empty());
        }
        assert_eq!(groups().len(), emojis::Group::iter().count());
    }
}
