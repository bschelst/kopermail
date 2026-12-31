// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the list shows when there is nothing in it, or not yet.

use lang::tr;
use super::*;

/// The demo shows the start screen (the snail) in stead of its mail.
pub(super) fn demo_starting() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| {
            let args: Vec<String> = std::env::args().collect();
            // only with --demo, a real run never hides its mail behind it
            args.iter().any(|a| a == "--demo") && args.iter().any(|a| a == "--demo-open=starting" || a == OPENING_DEMO)
        });
    *ON
}

const OPENING_DEMO: &str = "--demo-open=starting-sign-in";

/// The same screen, but then with the sign-in window on its way.
fn demo_opening() -> bool {
    demo_starting() && std::env::args().any(|a| a == OPENING_DEMO)
}

/// The empty list while the session starts: a turning spinner in the middle, what goes on
/// and that it takes a moment. A grey line at the top left was easy to miss.
/// `sign_in`: a window to sign in is on its way, then that is what it says.
fn starting_state(sign_in: bool, p: &Palette, mono: &'static str) -> Div {
    use gpui_kit::component::Sizable as _;
    let (title, text) = if sign_in {
        (
            tr!("Opening the sign-in window"),
            tr!("A browser window opens in a moment, sign in there with your account. It goes away by itself after that."),
        )
    } else {
        (
            tr!("Starting the browser login session"),
            tr!("Please wait, this takes a few seconds, on some company PCs up to a minute or two. Your mail shows up here."),
        )
    };
    v_flex()
        .w_full()
        .pt(px(72.))
        .pb_6()
        .px_6()
        .gap_3()
        .items_center()
        .child(
            gpui_kit::component::spinner::Spinner::new()
                .color(p.accent)
                .large(),
        )
        .child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(title),
        )
        .child(
            div()
                .text_sm()
                .text_color(p.muted)
                .text_center()
                .child(text),
        )
        .child(super::super::start_anim::crawling_snail(p, mono))
}

impl Shell {
    /// No mail to show: why, and a way out when there is no account.
    pub(super) fn empty_state(&self, busy: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        // the outbox and the drafts here say their own thing
        let local = matches!(
            self.selected_folder.as_deref(),
            Some(crate::accounts::OUTBOX | crate::accounts::LOCAL_DRAFTS)
        );
        if self.no_account() && !local {
            return div().child(self.no_account_state(p, cx));
        }
        if self.session_starting() {
            let sign_in = demo_opening()
                || matches!(self.session, outlook_core::SessionState::OpeningSignIn);
            return div().child(starting_state(sign_in, p, crate::docviewer::mono_font(crate::emoji_look::font_names(cx))));
        }
        if !busy
            && self.search_results.is_none()
            && let Some(why) = self.empty_why.clone()
        {
            return self.empty_why_state(&why, p, cx);
        }
        let hint: SharedString = self
            .archive_hint()
            .or_else(|| self.pst_hint())
            .or_else(|| self.search_folder_hint())
            .map_or_else(|| self.empty_hint().into(), Into::into);
        if busy {
            let out = v_flex().child(div().p_6().child(crate::ui::busy(hint, p)));
            return out.children(self.cancel_account_button(cx).map(|b| div().px_6().child(b)));
        }
        let icon = match self.selected_folder.as_deref() {
            _ if self.search_results.is_some() => IconName::Search,
            Some(crate::accounts::OUTBOX) => IconName::Send,
            Some(crate::accounts::LOCAL_DRAFTS) => IconName::Pencil,
            _ => IconName::Inbox,
        };
        // an added account that is not signed in: a way out
        super::super::empty_why::empty_box(icon, &hint, p).children(self.cancel_account_button(cx))
    }

    /// the browser session is still coming up, the list can only wait
    pub(super) fn session_starting(&self) -> bool {
        if self.demo {
            return demo_starting();
        }
        self.search_results.is_none()
            && matches!(
                self.session,
                outlook_core::SessionState::Starting | outlook_core::SessionState::OpeningSignIn
            )
    }

    pub(in crate::views) fn empty_hint(&self) -> &'static str {
        use outlook_core::SessionState as S;
        if self.search_results.is_some() {
            // the server still looks: not yet a "nothing"
            if self.server_searching.is_some() {
                return tr!("Not in the local cache. The server is still looking, its results show up here.");
            }
            if self.server_search {
                return tr!("The server found nothing either.");
            }
            return tr!("Nothing found in the local cache. Enter searches the server.");
        }
        // these live on this computer only, the session and the cache don't matter
        match self.selected_folder.as_deref() {
            Some(crate::accounts::OUTBOX) => {
                return tr!("The outbox is empty. Mail that can't go out right away waits here.");
            }
            Some(crate::accounts::LOCAL_DRAFTS) => {
                return tr!("No local drafts. When you write without a connection, the draft is kept here on this computer until it can go to Drafts.");
            }
            _ => {}
        }
        match self.session {
            _ if self.demo => tr!("This folder is empty."),
            S::Idle => tr!("Not signed in. Use Sign in in the status bar."),
            S::Starting => tr!("Starting the browser login session..."),
            S::OpeningSignIn => tr!("Opening the sign-in window..."),
            S::NeedsSignIn => tr!("Finish the sign-in in the browser window."),
            S::Ready { .. } if self.older_on_its_way() => tr!("Loading the mail of this folder..."),
            // the server has no older mail either: it is really empty
            S::Ready { .. } if self.selected_folder.as_ref().is_some_and(|f| self.no_older.contains(f)) => {
                tr!("This folder is empty.")
            }
            S::Ready { .. } => tr!("Nothing cached for this folder yet."),
            S::Failed(_) => tr!("The session failed, see the status bar."),
        }
    }
}
