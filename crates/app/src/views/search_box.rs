// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The search box of the top bar, like outlook: the scope list at the left inside the
//! box, the AI sparkle and the clear x at the right.

use lang::{tr, trn};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex};
use settings::SearchScope;

use crate::state::Shell;
use crate::theme::Palette;

/// The line under the title in search.
pub(crate) enum Subtitle {
    Plain(String),
    /// the server is asked on the moment
    Busy(String),
    Failed(String),
}

impl Shell {
    /// The scopes the list offers: All mailboxes only with more than one account.
    pub(crate) fn search_scopes(&self) -> Vec<SearchScope> {
        let mut all = vec![SearchScope::Folder, SearchScope::Mailbox];
        if !self.others.is_empty() {
            all.push(SearchScope::All);
        }
        all
    }

    /// The name of a scope; All with a group picked says the group.
    fn scope_label(&self, scope: SearchScope) -> String {
        match (scope, self.settings.account_groups.chosen_group()) {
            (SearchScope::All, Some(g)) => tr!("All in {group}", group = g.name),
            _ => scope.label().to_owned(),
        }
    }

    /// The box with its scope, sparkle and x.
    pub(crate) fn search_box(&self, p: &Palette, window: &gpui::Window, cx: &mut Context<Self>) -> AnyElement {
        let has_text = !self.search.read(cx).value().is_empty();
        let focused = gpui::Focusable::focus_handle(self.search.read(cx), cx).is_focused(window);
        let suffix = h_flex()
            .gap_0p5()
            .items_center()
            // the key that jumps here, like teams; gone while typing
            .children((!has_text && !focused).then(|| self.search_key_chip(p, cx)).flatten())
            .children(self.ai_on().then(|| self.search_sparkle(cx)))
            .children(has_text.then(|| {
                Button::new("search-clear")
                    .icon(IconName::Close)
                    .xsmall()
                    .ghost()
                    .tooltip(tr!("Clear and exit search (Esc)"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.exit_search(window, cx);
                        this.search.update(cx, |s, cx| s.focus(window, cx));
                    }))
            }));
        Input::new(&self.search)
            .small()
            .prefix(self.search_scope_button(p, cx))
            .suffix(suffix)
            .into_any_element()
    }

    /// "Ctrl K": the key of the jump list as it is set now (⌘K on a mac), a click opens it.
    fn search_key_chip(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cmd = crate::keymap::registry::find("app.jump")?;
        let keys = crate::keymap::keys::keys_of(&self.settings.shortcuts, cmd);
        let key = keys.first()?;
        let text = crate::keymap::keys::label(key).replace('+', " ");
        let hover = p.raised;
        Some(
            div()
                .id("search-jump-chip")
                .flex_none()
                .px_1()
                .mr_1()
                .border_1()
                .rounded_sm()
                .border_color(p.border)
                .text_xs()
                .text_color(p.muted)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr!("Jump to a mail, folder, person or setting")).build(window, cx))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.open_jump(window, cx)))
                .child(text)
                .into_any_element(),
        )
    }

    /// Ctrl+K or Ctrl+E: the search box gets the cursor with its text selected.
    pub(crate) fn jump_to_search(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
        window.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx);
    }

    /// The scope at the left, a small list: current folder, mailbox, all mailboxes.
    fn search_scope_button(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let current = self.search_scope();
        let scopes = self.search_scopes();
        let this = cx.entity().downgrade();
        let labels: Vec<String> = scopes.iter().map(|s| self.scope_label(*s)).collect();
        h_flex()
            .gap_1()
            .items_center()
            .child(div().text_color(p.muted).child(IconName::Search))
            .child(
                Button::new("search-scope")
                    .label(self.scope_label(current))
                    .dropdown_caret(true)
                    .xsmall()
                    .ghost()
                    .tooltip(tr!("Where to search"))
                    .dropdown_menu(move |menu, _, _| {
                        // check at the right, else the icon at the left eats it
                        let mut menu = menu.check_side(gpui_kit::component::Side::Right);
                        for (scope, label) in scopes.iter().copied().zip(&labels) {
                            let t = this.clone();
                            let icon = match scope {
                                SearchScope::Folder => IconName::Folder,
                                SearchScope::Mailbox => IconName::Inbox,
                                SearchScope::All => IconName::Mails,
                            };
                            menu = menu.item(
                                PopupMenuItem::new(label.clone())
                                    .icon(icon)
                                    .checked(scope == current)
                                    .on_click(move |_, _, cx| {
                                        let _ = t.update(cx, |s, cx| s.set_search_scope(scope, cx));
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(p.border))
            .into_any_element()
    }

    /// The sparkle: words to a search line. A stop while it works, grey without an
    /// assistant.
    fn search_sparkle(&self, cx: &mut Context<Self>) -> Button {
        if self.search_ai.busy {
            return Button::new("search-ai-stop")
                .icon(IconName::CircleStop)
                .xsmall()
                .ghost()
                .tooltip(tr!("Stop the AI"))
                .on_click(cx.listener(|this, _, _, cx| this.search_ai_stop(cx)));
        }
        let ready = self.ai_ready();
        Button::new("search-ai")
            .icon(IconName::Sparkles)
            .xsmall()
            .ghost()
            .disabled(!ready)
            .tooltip(if ready {
                tr!("AI: turn your words into a search")
            } else {
                tr!("AI: pick an assistant first in Settings > AI assistants")
            })
            .on_click(cx.listener(|this, _, _, cx| this.search_ai_build(cx)))
    }

    /// The muted line under the title in search: where it looked and what Enter does.
    /// While the server looks it says so (with a spinner), after it how it ended.
    pub(crate) fn list_subtitle(&self, cx: &gpui::App) -> Option<Subtitle> {
        self.search_results.as_ref()?;
        let now = self.search.read(cx).value().trim().to_owned();
        let where_ = self.search_where();
        if self.server_searching.as_deref() == Some(now.as_str()) {
            return Some(Subtitle::Busy(tr!("{place}, searching the server…", place = where_)));
        }
        // what the servers of the other accounts said (scope All mailboxes)
        let more = self.server_more.as_ref().filter(|m| m.asked == now);
        if more.is_some_and(|m| m.pending > 0) {
            return Some(Subtitle::Busy(tr!(
                "{place}, searching the servers of the other accounts…",
                place = where_
            )));
        }
        let missed = match more.map_or(0, |m| m.missed) {
            0 => String::new(),
            n => trn!(n, ", {n} mailbox not reached", ", {n} mailboxes not reached"),
        };
        match &self.server_outcome {
            Some((asked, Ok((found, new)))) if *asked == now => {
                return Some(Subtitle::Plain(match more {
                    Some(m) => tr!(
                        "{place}, the servers found {found} ({new} new){missed}",
                        place = where_,
                        found = found + m.found,
                        new = new + m.new,
                        missed = missed
                    ),
                    None => tr!(
                        "{place}, the server found {found} ({new} new){missed}",
                        place = where_,
                        found = found,
                        new = new,
                        missed = missed
                    ),
                }));
            }
            Some((asked, Err(e))) if *asked == now => {
                let e: String = e.chars().filter(|c| !c.is_control()).take(160).collect();
                let others = more
                    .map(|m| tr!(", the other mailboxes found {found}", found = m.found))
                    .unwrap_or_default();
                return Some(Subtitle::Failed(tr!(
                    "{place}, the server search failed: {e}{others}{missed}. Enter tries again",
                    place = where_,
                    e = e,
                    others = others,
                    missed = missed
                )));
            }
            _ => {}
        }
        if let Some(m) = more {
            // the open account has no outlook server (imap), only the others answered
            return Some(Subtitle::Plain(tr!(
                "{place}, the servers of the other accounts found {found} ({new} new){missed}",
                place = where_,
                found = m.found,
                new = m.new,
                missed = missed
            )));
        }
        Some(Subtitle::Plain(if self.server_search {
            tr!("{place}, found on the server", place = where_)
        } else if self.handle.is_some() {
            tr!("{place}, Enter searches the server", place = where_)
        } else {
            tr!("{place}, on this computer", place = where_)
        }))
    }

    fn search_where(&self) -> String {
        let scope = self.search_scope();
        match scope {
            SearchScope::Folder => self
                .scope_folder()
                .and_then(|id| self.folders.iter().find(|f| f.id == id))
                .map(|f| tr!("In {folder}", folder = f.name))
                .unwrap_or_else(|| scope.label().into()),
            s => self.scope_label(s),
        }
    }

    /// The row under the title while results show: exit search, and the found mails to
    /// the AI panel.
    pub(crate) fn search_actions(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hits = self.search_results.as_ref()?;
        let exit = Button::new("search-exit")
            .icon(IconName::Close)
            .label(tr!("Exit search"))
            .xsmall()
            .outline()
            .tooltip(tr!("Back to the folder (Esc in the search box)"))
            .on_click(cx.listener(|this, _, window, cx| this.exit_search(window, cx)));
        let ask = self.ai_on().then(|| {
            let ready = self.ai_ready();
            Button::new("search-ask-ai")
                .icon(IconName::Sparkles)
                .label(tr!("Ask AI about these results"))
                .xsmall()
                // a real button like Exit search, the ghost one looked like plain text
                .outline()
                .disabled(!ready || hits.is_empty())
                .tooltip(if !ready {
                    tr!("Pick an assistant first in Settings > AI assistants")
                } else if hits.is_empty() {
                    tr!("Nothing found to ask about")
                } else {
                    tr!("Open the AI panel with the first 30 found mails, then type your question")
                })
                .on_click(cx.listener(|this, _, window, cx| this.ask_ai_about_results(window, cx)))
        });
        Some(
            h_flex()
                .flex_wrap()
                .gap_2()
                .px_4()
                .py_1()
                .items_center()
                .border_b_1()
                .border_color(p.border)
                .child(exit)
                // the AI on the right side of the row, away from Exit search
                .child(div().flex_1())
                .children(ask)
                .into_any_element(),
        )
    }

    /// The last row of the hint and global panels: the words to the AI. None with AI off
    /// or an empty box.
    pub(crate) fn search_ai_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ai_on() || self.search_ai.busy {
            return None;
        }
        let text = self.search.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return None;
        }
        let ready = self.ai_ready();
        let hover = p.raised;
        let words: String = text.chars().take(60).collect();
        let row = h_flex()
            .id("search-ai-row")
            .gap_3()
            .px_3()
            .py_1p5()
            .items_center()
            .border_t_1()
            .border_color(p.border)
            .child(div().flex_none().text_color(p.accent).child(IconName::Sparkles))
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr!("AI: turn into a search")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(p.muted)
                    .child(if ready {
                        format!("\"{words}\"")
                    } else {
                        tr!("pick an assistant first in Settings > AI assistants").to_owned()
                    }),
            );
        let row = if ready {
            row.cursor_pointer()
                .hover(move |s| s.bg(hover))
                // on mouse down: on click the box lost its focus and the panel is gone
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.search_ai_build(cx)),
                )
        } else {
            row.opacity(0.6)
        };
        Some(row.into_any_element())
    }
}
