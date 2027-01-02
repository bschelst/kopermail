// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Why the list shows no mail while the folder has some: they are on the other tab
//! (Focused or Other) or a filter hides them. With a button to get to them.

use lang::{tr, trc, trn};
use gpui::{Context, Div, FontWeight, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};

use crate::accounts::ALL_INBOXES;
use crate::list_view::ListFilter;
use crate::state::Shell;
use crate::theme::Palette;

/// counting more than this in the other tab says nothing extra
const COUNT_MAX: u32 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmptyWhy {
    /// a filter hides all the mails that are loaded, how it is called
    Filter(String),
    /// nothing on this tab, `n` mails on the other one
    OtherTab { show: store::Focus, n: u32 },
}

fn tab_name(f: store::Focus) -> &'static str {
    match f {
        store::Focus::Focused => tr!("Focused"),
        store::Focus::Other => trc!("inbox|Other"),
        store::Focus::All => tr!("All"),
    }
}

/// the tab next to this one, None where there are no tabs
fn other_tab(f: store::Focus) -> Option<store::Focus> {
    match f {
        store::Focus::Focused => Some(store::Focus::Other),
        store::Focus::Other => Some(store::Focus::Focused),
        store::Focus::All => None,
    }
}

/// An empty list in the middle of the pane: an icon, what is empty and one line about
/// why. The same for every folder, a grey sentence in the corner looked unfinished.
fn empty_parts(icon: IconName, title: String, text: String, p: &Palette) -> Div {
    v_flex()
        .w_full()
        .pt(crate::theme::spx(64.))
        .pb_6()
        .px_6()
        .gap_2()
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(56.))
                .mb_2()
                .rounded_full()
                .bg(p.raised)
                .text_color(p.muted)
                .child(Icon::new(icon).size(px(26.))),
        )
        .child(
            div()
                .text_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(title),
        )
        .when(!text.is_empty(), |d| {
            d.child(
                div()
                    .max_w(crate::theme::spx(340.))
                    .mb_2()
                    .text_center()
                    .text_sm()
                    .text_color(p.muted)
                    .child(text),
            )
        })
}

/// The first sentence of a hint is the title, the rest comes under it.
fn split_hint(hint: &str) -> (String, String) {
    let (title, text) = hint.split_once(". ").unwrap_or((hint, ""));
    // the dots of "Loading..." stay
    let title = match title.strip_suffix('.') {
        Some(t) if !t.ends_with('.') => t,
        _ => title,
    };
    (title.to_owned(), text.to_owned())
}

/// `empty_parts` for a hint of one or more sentences.
pub(super) fn empty_box(icon: IconName, hint: &str, p: &Palette) -> Div {
    let (title, text) = split_hint(hint);
    empty_parts(icon, title, text, p)
}

impl EmptyWhy {
    fn title(&self) -> String {
        match self {
            Self::Filter(f) => tr!("No mail fits the filter \"{f}\"", f = f),
            Self::OtherTab { show, .. } => {
                tr!("Nothing in {tab}", tab = other_tab(*show).map_or(tr!("this list"), tab_name))
            }
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Filter(_) => tr!("The filter looks only in the mails that are loaded here.").into(),
            Self::OtherTab { show, n } => {
                let count = match n {
                    n if *n >= COUNT_MAX => tr!("{n} mails or more", n = COUNT_MAX),
                    n => trn!(*n as usize, "{n} mail", "{n} mails"),
                };
                tr!("This inbox has {count} in {tab}.", count = count, tab = tab_name(*show))
            }
        }
    }

    fn button(&self) -> String {
        match self {
            Self::Filter(_) => tr!("Clear filter").into(),
            Self::OtherTab { show, .. } => tr!("Show {tab}", tab = tab_name(*show)),
        }
    }
}

impl Shell {
    /// After the list was read: `before` is how many mails there were without the filter.
    pub(crate) fn note_empty_why(&mut self, before: usize) {
        self.empty_why = if self.messages.is_empty() { self.find_empty_why(before) } else { None };
    }

    fn find_empty_why(&mut self, before: usize) -> Option<EmptyWhy> {
        if before > 0 {
            let name = match (&self.list_text_filter, self.list_filter) {
                (Some(t), ListFilter::All) => t.label(),
                (Some(t), f) => format!("{}, {}", f.label(), t.label()),
                (None, f) => f.label().to_owned(),
            };
            return Some(EmptyWhy::Filter(name));
        }
        let show = other_tab(self.list_focus())?;
        let n = if self.selected_folder.as_deref() == Some(ALL_INBOXES) {
            let now = std::mem::replace(&mut self.focus_tab, show);
            let n = self.all_inboxes(COUNT_MAX).len();
            self.focus_tab = now;
            n
        } else {
            let id = self.selected_folder.as_deref()?;
            let store = self.store.lock().ok()?;
            // who waits is not on that tab either, so look past the first ones
            let limit = if self.has_new_senders() { store::MAX_LIST } else { COUNT_MAX };
            store.messages_in(id, show, limit).map_or(0, |l| {
                l.iter().filter(|m| self.in_this_list(m)).take(COUNT_MAX as usize).count()
            })
        };
        (n > 0).then_some(EmptyWhy::OtherTab { show, n: n as u32 })
    }

    /// The filter of a sender or subject as a search on the server, for the button under
    /// a empty filter: the mails may be there, only not loaded.
    fn filter_as_search(&self) -> Option<String> {
        filter_query(self.list_text_filter.as_ref()?)
    }

    /// What to say in the empty list, with the button that shows the mails.
    pub(super) fn empty_why_state(&self, why: &EmptyWhy, p: &Palette, cx: &mut Context<Self>) -> Div {
        let go = why.clone();
        let icon = match why {
            EmptyWhy::Filter(_) => IconName::Funnel,
            EmptyWhy::OtherTab { .. } => IconName::Inbox,
        };
        let search = matches!(why, EmptyWhy::Filter(_)).then(|| self.filter_as_search()).flatten();
        let search = search.map(|q| {
            Button::new("empty-why-search")
                .label(tr!("Search the whole mailbox"))
                .small()
                .ghost()
                .on_click(cx.listener(move |s, _, window, cx| {
                    let q = q.clone();
                    s.list_text_filter = None;
                    s.list_filter = ListFilter::All;
                    // in the box too, so the user sees what is asked and can change it
                    s.search.update(cx, |i, cx| i.set_value(q.clone(), window, cx));
                    s.search_server(q, cx);
                    cx.notify();
                }))
        });
        let show = Button::new("empty-why")
            .label(why.button())
            .small()
            .primary()
            .on_click(cx.listener(move |s, _, _, cx| {
                match &go {
                    EmptyWhy::Filter(_) => {
                        s.list_filter = ListFilter::All;
                        s.list_text_filter = None;
                    }
                    EmptyWhy::OtherTab { show, .. } => s.focus_tab = *show,
                }
                s.selected_message = None;
                s.selection.clear();
                s.reload_from_store();
                cx.notify();
            }));
        // one row: what most want first, the rest quiet next to it
        empty_parts(icon, why.title(), why.text(), p).child(
            h_flex()
                .flex_wrap()
                .justify_center()
                .gap_2()
                .child(show)
                .children(search)
                .children(self.older_button(cx).map(|b| b.ghost())),
        )
    }
}

/// The filter as a search line. The address comes from a mail header: no spaces or
/// quotes in it, else it adds own search words. Nothing left gives no button.
fn filter_query(f: &crate::list_view::TextFilter) -> Option<String> {
    match f {
        crate::list_view::TextFilter::From(a) => {
            let a: String = a.chars().filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\'')).collect();
            (!a.is_empty()).then(|| format!("from:{a}"))
        }
        crate::list_view::TextFilter::Subject(s) => {
            let s = s.replace('"', "");
            let s = s.trim();
            (!s.is_empty()).then(|| format!("subject:\"{s}\""))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_gives_a_safe_search_line() {
        use crate::list_view::TextFilter as F;
        let q = |f: F| filter_query(&f);
        assert_eq!(q(F::From("a@b.c hasattachment:yes".into())).as_deref(), Some("from:a@b.chasattachment:yes"));
        assert_eq!(q(F::From("\"x@y.z".into())).as_deref(), Some("from:x@y.z"));
        assert_eq!(q(F::From(" \" ".into())), None);
        assert_eq!(q(F::Subject("say \"hi\"".into())).as_deref(), Some("subject:\"say hi\""));
        assert_eq!(q(F::Subject(" \"\" ".into())), None);
    }

    #[test]
    fn says_where_the_mails_are() {
        let w = EmptyWhy::OtherTab { show: store::Focus::Focused, n: 2 };
        assert_eq!(w.title(), "Nothing in Other");
        assert_eq!(w.text(), "This inbox has 2 mails in Focused.");
        assert_eq!(w.button(), "Show Focused");
        let one = EmptyWhy::OtherTab { show: store::Focus::Other, n: 1 };
        assert_eq!(one.text(), "This inbox has 1 mail in Other.");
        let many = EmptyWhy::OtherTab { show: store::Focus::Other, n: COUNT_MAX };
        assert!(many.text().contains("100 mails or more"));
    }

    #[test]
    fn the_first_sentence_is_the_title() {
        let s = |h| split_hint(h);
        assert_eq!(s("No drafts. They go here."), ("No drafts".into(), "They go here.".into()));
        assert_eq!(s("This folder is empty."), ("This folder is empty".into(), String::new()));
        assert_eq!(s("Loading the folder..."), ("Loading the folder...".into(), String::new()));
    }

    #[test]
    fn a_folder_without_tabs_has_no_other_tab() {
        assert_eq!(other_tab(store::Focus::All), None);
        assert_eq!(other_tab(store::Focus::Other), Some(store::Focus::Focused));
    }
}
