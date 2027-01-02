// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The welcome popup at the very first start: logo, name, and which account to begin
//! with. Not everyone has a work account, so nothing signs in before a choice is made.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use outlook_core::SessionState;

use crate::state::Shell;
use crate::theme::Palette;

const CARD_W: f32 = 560.;
const LOGO: f32 = 72.;

/// The kinds of account the welcome popup offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Work,
    Personal,
    Gmail,
    Other,
}

impl Choice {
    const ALL: [Choice; 4] = [Choice::Work, Choice::Personal, Choice::Gmail, Choice::Other];

    fn id(self) -> &'static str {
        match self {
            Choice::Work => "onboard-work",
            Choice::Personal => "onboard-personal",
            Choice::Gmail => "onboard-gmail",
            Choice::Other => "onboard-other",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Choice::Work => tr!("Microsoft 365"),
            Choice::Personal => "Outlook.com",
            Choice::Gmail => "Gmail",
            Choice::Other => tr!("iCloud, Yahoo or other (IMAP, POP3)"),
        }
    }

    fn text(self) -> &'static str {
        match self {
            Choice::Work => tr!("A work or school account, with calendar, Teams, OneDrive and Org"),
            Choice::Personal => tr!("A personal Microsoft account: outlook.com, hotmail, live"),
            Choice::Gmail => tr!("Gmail with an app password (or Sign in with Google, that needs a Google client id)"),
            Choice::Other => tr!("Any mail server with IMAP or POP3 and SMTP, with an (app) password"),
        }
    }
}

impl Shell {
    /// The first account was never used: no address saved, no folders and no session that
    /// is busy. The browser profile says nothing, a sign-in that failed leaves one too.
    pub(crate) fn primary_unused(&self) -> bool {
        let never = || {
            let address = self.settings.general.account.as_deref();
            address.is_none_or(str::is_empty) && !self.primary_in_use()
        };
        !self.demo && (self.removing_first || never())
    }

    /// The first account has folders, or a session that signs in or runs. On a gateway its
    /// address is only known after the sign-in, till then the session tells it.
    fn primary_in_use(&self) -> bool {
        let busy = |session: &SessionState, handle: bool| {
            handle && !matches!(session, SessionState::Failed(_))
        };
        if self.active_id == crate::accounts::PRIMARY {
            return !self.folders.is_empty() || busy(&self.session, self.handle.is_some());
        }
        self.others
            .iter()
            .find(|o| o.id == crate::accounts::PRIMARY)
            .is_some_and(|o| !o.folders.is_empty() || busy(&o.session, o.handle.is_some()))
    }

    /// `what` needs an account and there is none: says so and asks for one.
    pub(crate) fn needs_account(&mut self, what: &str, cx: &mut Context<Self>) -> bool {
        if !self.no_account() {
            return false;
        }
        self.notice = Some(tr!("{what}: add an account first", what = what));
        self.onboarding = true;
        cx.notify();
        true
    }

    /// An unused first account stays out of the lists once another account is there,
    /// else it shows as a Microsoft 365 account that nobody asked for.
    pub(crate) fn hidden_account(&self, id: &str) -> bool {
        id == crate::accounts::PRIMARY && self.primary_unused()
    }

    /// At start: a brand new install gets the welcome popup, an install with only added
    /// accounts opens the first of those in stead of the empty first one.
    pub(crate) fn start_onboarding(&mut self, cx: &mut Context<Self>) {
        if !self.primary_unused() {
            return;
        }
        match self.settings.accounts.first().map(|a| a.id.clone()) {
            Some(id) => self.switch_account(&id, cx),
            None => {
                tracing::info!("first start: welcome popup asks for the first account");
                self.onboarding = true;
            }
        }
        cx.notify();
    }

    /// A new added account while the first one is unused: that one is shown in stead.
    pub(crate) fn open_if_first(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.active_id == crate::accounts::PRIMARY && self.primary_unused() {
            self.switch_account(id, cx);
        }
    }

    fn onboard_pick(&mut self, choice: Choice, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.onboarding = false;
        tracing::info!("welcome popup: {choice:?} chosen");
        match choice {
            // the place of the first account is not free yet, an added one works the same
            Choice::Work if self.removing_first => self.add_account(cx),
            Choice::Work => {
                self.mark_for_gateway(crate::accounts::PRIMARY, cx);
                self.start_session(cx);
                self.notice = Some(tr!("Sign in with your work or school account").into());
            }
            Choice::Personal => self.add_personal_account(cx),
            Choice::Gmail => {
                self.open_section(crate::settings::Section::Account, window, cx);
                self.open_gmail_form(window, cx);
            }
            Choice::Other => {
                self.open_section(crate::settings::Section::Account, window, cx);
                self.open_imap_form(window, cx);
            }
        }
        cx.notify();
    }

    /// The welcome popup over the main window, None when it is not wanted.
    pub(crate) fn onboarding_layer(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.onboarding {
            return None;
        }
        let name = self
            .settings
            .appearance
            .title
            .clone()
            .unwrap_or_else(|| settings::DISPLAY_NAME.to_owned());
        let head = v_flex()
            .items_center()
            .gap_2()
            .pt_10()
            .pb_6()
            .px_10()
            .child(gpui::img(crate::ui::app_logo()).size(px(LOGO)))
            .child(
                div()
                    .pt_2()
                    .text_3xl()
                    .text_center()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(p.text)
                    .child(tr!("Welcome to {name}", name = name)),
            )
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(p.muted)
                    .child(tr!("Pick the account to start with. More can be added later in Settings.")),
            );
        let choices = Choice::ALL
            .iter()
            .fold(v_flex().gap_2().px_10().pb_8(), |list, c| {
                list.child(choice_row(*c, p, cx))
            });
        let footer = h_flex()
            .flex_none()
            .px_10()
            .py_3()
            .justify_end()
            .bg(p.raised)
            .border_t_1()
            .border_color(p.border)
            .child(
                Button::new("onboard-later")
                    .label(tr!("Later"))
                    .outline()
                    .tooltip(tr!("You can add an account later in Settings > Accounts."))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.onboarding = false;
                        cx.notify();
                    })),
            );
        let card = v_flex()
            .id("onboard-card")
            .w(crate::theme::spx(CARD_W))
            .max_h_full()
            .overflow_hidden()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_lg()
            .shadow_xl()
            .on_click(|_, _, cx| cx.stop_propagation())
            // in a small window this part scrolls, Later stays on screen
            .child(
                v_flex()
                    .relative()
                    .min_h_0()
                    .child(
                        div()
                            .id("onboard-body")
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.modal.welcome_scroll)
                            .child(head)
                            .child(choices)
                            .child(div().px_10().child(self.new_account_ahead_row(p, cx)))
                            .child(
                                div().px_10().pt_3().pb_6().child(self.new_account_gateway_row(p, cx)),
                            ),
                    )
                    .vertical_scrollbar(&self.modal.welcome_scroll),
            )
            .child(footer);
        // no close on a click next to it: the first start needs a real answer or Later
        let layer = div()
            .id("onboard-layer")
            .absolute()
            .inset_0()
            .py_4()
            .bg(gpui::hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .child(card);
        // Esc is Later, Enter does nothing: there is no default account
        Some(
            self.modal_keys(layer, crate::modal::Modal::Onboarding, cx)
                .into_any_element(),
        )
    }
}

/// One account kind as a wide button: its mark, the name and one line under it.
fn choice_row(c: Choice, p: &Palette, cx: &mut Context<Shell>) -> impl gpui::IntoElement {
    let mark = match c {
        Choice::Work | Choice::Personal => ms_squares(),
        // the same mark as the Add Gmail account button in the settings
        Choice::Gmail => div()
            .w(px(18.))
            .flex()
            .justify_center()
            .child(crate::settings::account_list::gmail_logo()),
        Choice::Other => div()
            .text_color(p.accent)
            .child(gpui_kit::component::Icon::new(IconName::Mail).size(px(18.))),
    };
    let accent = p.accent;
    h_flex()
        .id(c.id())
        .gap_4()
        .px_4()
        .py_3()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .cursor_pointer()
        .hover(move |s| s.border_color(accent))
        .child(
            div()
                .flex_none()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .child(mark),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(c.title()),
                )
                // wraps to a second line, the Microsoft 365 one was cut at "Teams..."
                .child(div().text_sm().text_color(p.muted).child(c.text())),
        )
        .when(c == Choice::Work, |d| {
            d.child(
                div()
                    .flex_none()
                    .px_2()
                    .py(px(1.))
                    .rounded_full()
                    .border_1()
                    .border_color(p.accent)
                    .text_xs()
                    .text_color(p.accent)
                    .child(tr!("Most used")),
            )
        })
        .on_click(cx.listener(move |this, _, window, cx| this.onboard_pick(c, window, cx)))
}

/// The four microsoft squares, a bit bigger than the ones on the badges.
fn ms_squares() -> Div {
    let sq = |c: u32| div().size(px(9.)).bg(gpui::rgb(c));
    let row = |a, b| div().flex().gap(px(1.)).child(sq(a)).child(sq(b));
    div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .child(row(0xf25022, 0x7fba00))
        .child(row(0x00a4ef, 0xffb900))
}
