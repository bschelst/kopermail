// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The filter of the folder tree: a search button in the account header opens a
//! quiet box, a folder stays when its name has the text and so do the folders
//! above it, so you still see where it is. With a filter the closed folders open,
//! else a match under a closed one stayed hidden. First it was a box that was
//! always there with a orange border, tight under the header: to loud.

use lang::tr;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable as _, h_flex};
use outlook_core::Folder;

use crate::state::Shell;
use crate::theme::Palette;

/// which rows of the tree stay for `query`, None when there is no filter
pub(crate) fn keep(rows: &[(usize, &Folder)], query: &str) -> Option<Vec<bool>> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let mut keep = vec![false; rows.len()];
    for (i, (depth, f)) in rows.iter().enumerate() {
        if !f.name.to_lowercase().contains(&q) {
            continue;
        }
        keep[i] = true;
        // the parents: going back, each row less deep is the next one up
        let mut want = *depth;
        for j in (0..i).rev() {
            if want == 0 {
                break;
            }
            if rows[j].0 < want {
                keep[j] = true;
                want = rows[j].0;
            }
        }
    }
    Some(keep)
}

impl Shell {
    pub(crate) fn folder_filter_text(&self, cx: &gpui::App) -> String {
        self.folder_filter.read(cx).value().to_string()
    }

    /// The hints in the boxes that live as long as the window, in the language of now.
    pub(crate) fn translate_hints(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.hints_lang == lang::current() {
            return;
        }
        self.hints_lang = lang::current();
        for (field, hint) in [
            (&self.search, tr!("Search")),
            (&self.account_menu_search, tr!("Search an account")),
            (&self.folder_filter, tr!("Filter folders")),
            (&self.storage_filter, tr!("Filter folders")),
            (&self.addon_filter, tr!("Search add-ons")),
        ] {
            field.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        }
        // these are only there after their page was open
        for (field, hint) in [
            (&self.settings_search, tr!("Search settings")),
            (&self.shortcuts_ui.search, tr!("Search commands or keys")),
        ] {
            if let Some(field) = field {
                field.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
            }
        }
        if let Some(field) = &self.find.input {
            field.update(cx, |s, cx| s.set_placeholder(tr!("Find in this mail"), window, cx));
        }
    }

    /// the box is there when opened or while it still filters
    pub(crate) fn folder_filter_shown(&self, cx: &gpui::App) -> bool {
        self.folder_filter_open || !self.folder_filter_text(cx).trim().is_empty()
    }

    fn close_folder_filter(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.folder_filter_open = false;
        self.folder_filter.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    /// the small search button next to + in the account header
    pub(crate) fn folder_filter_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("folder-filter")
            .icon(IconName::Funnel)
            .xsmall()
            .ghost()
            .tooltip(tr!("Filter folders"))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.folder_filter_shown(cx) {
                    this.close_folder_filter(window, cx);
                } else {
                    this.folder_filter_open = true;
                    this.folder_filter.update(cx, |s, cx| s.focus(window, cx));
                    cx.notify();
                }
            }))
    }

    /// flat like the rows under it, lined up with the folder names; esc closes it
    pub(crate) fn folder_filter_row(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .px_3()
            .pb_1()
            // esc is a action of the input (it empties the box) and never came here as
            // a key, so the box stayed: the action caught before the input gets it
            .capture_action(cx.listener(
                |this, _: &gpui_kit::component::input::Escape, window, cx| {
                    this.close_folder_filter(window, cx);
                },
            ))
            .child(
                h_flex().rounded_md().bg(p.raised).child(
                    Input::new(&self.folder_filter)
                        .xsmall()
                        .bordered(false)
                        .focus_bordered(false)
                        .prefix(div().text_color(p.muted).child(IconName::Search))
                        .cleanable(true),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str) -> Folder {
        Folder { name: name.into(), ..Default::default() }
    }

    #[test]
    fn a_match_keeps_its_parents_not_its_siblings() {
        let (inbox, alpha, beta, sent) = (f("Inbox"), f("Project Alpha"), f("Beta"), f("Sent Items"));
        let rows = vec![(0, &inbox), (1, &alpha), (1, &beta), (0, &sent)];
        assert_eq!(keep(&rows, "  "), None);
        assert_eq!(keep(&rows, "ALPHA"), Some(vec![true, true, false, false]));
        assert_eq!(keep(&rows, "sent"), Some(vec![false, false, false, true]));
        assert_eq!(keep(&rows, "zzz"), Some(vec![false; 4]));
    }
}
