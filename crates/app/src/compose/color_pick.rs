// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Highlight and Font colour like outlook: a split button. The icon has a bar under it in
//! the colour it puts on, a click there puts that colour on, the arrow picks another
//! one. The last picked colour stays for the next click (in every editor of the app).

use lang::tr;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{
    AnyElement, Entity, Hsla, IntoElement as _, ParentElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};

use crate::editor::RichEditor;

/// yellow and red out of the box, like outlook
const START_HIGHLIGHT: u32 = 0xffff00;
const START_FONT: u32 = 0xc50f1f;

static LAST_HIGHLIGHT: AtomicU32 = AtomicU32::new(START_HIGHLIGHT);
static LAST_FONT: AtomicU32 = AtomicU32::new(START_FONT);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    Highlight,
    Font,
}

impl Which {
    fn slot(self) -> &'static AtomicU32 {
        match self {
            Which::Highlight => &LAST_HIGHLIGHT,
            Which::Font => &LAST_FONT,
        }
    }

    /// the colour a click on the icon puts on
    pub(crate) fn last(self) -> u32 {
        self.slot().load(Ordering::Relaxed) & 0xff_ffff
    }

    pub(crate) fn remember(self, rgb: u32) {
        self.slot().store(rgb & 0xff_ffff, Ordering::Relaxed);
    }

    fn none_label(self) -> &'static str {
        match self {
            Which::Highlight => tr!("No highlight"),
            Which::Font => tr!("Automatic"),
        }
    }

    fn pick_tip(self) -> &'static str {
        match self {
            Which::Highlight => tr!("Pick a highlight color"),
            Which::Font => tr!("Pick a font color"),
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Which::Highlight => tr!("Highlight"),
            Which::Font => tr!("Font color"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Which::Highlight => IconName::Highlighter,
            Which::Font => IconName::Baseline,
        }
    }

    fn put(self, e: &mut RichEditor, rgb: Option<u32>, cx: &mut gpui::Context<RichEditor>) {
        match self {
            Which::Highlight => e.style(cx, move |s| s.highlight = rgb),
            Which::Font => e.style(cx, move |s| s.color = rgb),
        }
    }
}

pub(crate) fn rgb(c: u32) -> Hsla {
    gpui::rgb(c & 0xff_ffff).into()
}

/// A small square in a colour, for menus and pen buttons.
pub(crate) fn swatch(c: Hsla, size: f32) -> gpui::Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded_sm()
        .border_1()
        .border_color(gpui::black().opacity(0.25))
        .bg(c)
}

/// The icon with the colour bar under it.
pub(crate) fn icon_with_bar(icon: IconName, bar: Hsla) -> gpui::Div {
    v_flex()
        .items_center()
        .gap(px(1.))
        .child(Icon::new(icon).size(px(14.)))
        .child(
            div()
                .w(px(16.))
                .h(px(4.))
                .rounded_sm()
                .border_1()
                .border_color(gpui::black().opacity(0.3))
                .bg(bar),
        )
}

/// The split button for one editor; `now` is the colour at the cursor (for the tick).
pub(crate) fn split_button(
    id: &'static str,
    editor: Entity<RichEditor>,
    which: Which,
    now: Option<u32>,
    list: &'static [(&'static str, u32)],
) -> AnyElement {
    let last = which.last();
    let main = {
        let editor = editor.clone();
        Button::new(id)
            .small()
            .ghost()
            .tooltip(format!("{} ({})", which.tip(), name_of(list, last)))
            .child(icon_with_bar(which.icon(), rgb(last)))
            .on_click(move |_, window, cx| {
                let c = which.last();
                editor.update(cx, |e, cx| which.put(e, Some(c), cx));
                let f = editor.read(cx).focus.clone();
                window.focus(&f, cx);
            })
    };
    let arrow = Button::new((id, 1usize))
        .small()
        .ghost()
        .w(px(16.))
        .tooltip(which.pick_tip())
        .dropdown_caret(true)
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu;
            let mut entries: Vec<(&'static str, Option<u32>)> = vec![(which.none_label(), None)];
            entries.extend(list.iter().map(|(n, c)| (lang::text(n), Some(*c))));
            for (name, c) in entries {
                let editor = editor.clone();
                let item = PopupMenuItem::element(move |_, _| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(match c {
                            Some(c) => swatch(rgb(c), 14.),
                            None => swatch(gpui::transparent_black(), 14.),
                        })
                        .child(name)
                })
                .checked(now == c)
                .on_click(move |_, window, cx| {
                    if let Some(c) = c {
                        which.remember(c);
                    }
                    editor.update(cx, |e, cx| which.put(e, c, cx));
                    let f = editor.read(cx).focus.clone();
                    window.focus(&f, cx);
                });
                menu = menu.item(item);
            }
            menu
        });
    h_flex().flex_none().child(main).child(arrow).into_any_element()
}

/// The name of a colour of the list, else its hex.
pub(crate) fn name_of(list: &[(&str, u32)], c: u32) -> String {
    list.iter()
        .find(|(_, x)| *x == c)
        .map(|(n, _)| (*n).to_owned())
        .unwrap_or_else(|| format!("#{c:06x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_yellow_and_red_and_remembers() {
        assert_eq!(START_HIGHLIGHT, 0xffff00);
        Which::Font.remember(0x107c10);
        assert_eq!(Which::Font.last(), 0x107c10);
        // only the colour, a stray alpha byte is dropped
        Which::Font.remember(0xff0f6cbd);
        assert_eq!(Which::Font.last(), 0x0f6cbd);
        Which::Font.remember(START_FONT);
    }

    #[test]
    fn colour_names() {
        let list = [("Yellow", 0xffff00)];
        assert_eq!(name_of(&list, 0xffff00), "Yellow");
        assert_eq!(name_of(&list, 0x12), "#000012");
    }
}
