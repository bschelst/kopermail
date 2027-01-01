// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A bar under the top bar while an account waits for its sign-in in the browser
//! window. With more accounts the window alone did not say for which one. A Sign in
//! button per account brings its sign-in window (back) in view.

use lang::tr;
use std::time::{Duration, Instant};

use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use outlook_core::SessionState;

use crate::state::Shell;
use crate::theme::Palette;

/// more accounts waiting than this: the rest as "and N more"
const MAX_SHOWN: usize = 3;
/// the widest a name in a chip gets, a longer one is cut (all of it in the tooltip)
const CHIP_NAME_W: f32 = 180.;

/// How many waiting accounts get a chip: one line under the title, never a wrap.
pub(crate) fn chips_for(window_w: f32) -> usize {
    match window_w {
        w if w <= 0. || w >= 1400. => MAX_SHOWN,
        w if w >= 1000. => 2,
        _ => 1,
    }
}

/// The short name on a chip: the name, else the address.
fn chip_name(name: &str, address: &str) -> String {
    let name = name.trim();
    if name.is_empty() { address.trim().to_owned() } else { name.to_owned() }
}
/// a click on Sign in shows "Opening..." this long, a second click does nothing then
const OPENING: Duration = Duration::from_secs(15);

/// One account that waits for its sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub id: String,
    pub name: String,
    pub address: String,
}

/// "Name (address)", or the one of them there is
pub(crate) fn who_text(name: &str, address: &str) -> String {
    let (name, address) = (name.trim(), address.trim());
    match (name.is_empty(), address.is_empty()) {
        (false, false) if !name.eq_ignore_ascii_case(address) => format!("{name} ({address})"),
        (false, _) => name.to_owned(),
        (true, false) => address.to_owned(),
        (true, true) => tr!("a new account").to_owned(),
    }
}

/// The waiting accounts: the open one (when it waits) first, then the others that
/// wait, without the open one twice.
pub(crate) fn waiting_list(
    active: Option<Waiting>,
    others: impl IntoIterator<Item = Waiting>,
) -> Vec<Waiting> {
    let mut out: Vec<Waiting> = active.into_iter().collect();
    for w in others {
        if !out.iter().any(|o| o.id == w.id) {
            out.push(w);
        }
    }
    out
}

/// The account waits for a person: its sign-in window is open, or it was open so long
/// that the session gave up. In both cases only Sign in gets the mail going again.
pub(crate) fn wants_sign_in(state: &SessionState) -> bool {
    match state {
        SessionState::NeedsSignIn => true,
        SessionState::Failed(e) => session::sign_in_timed_out(e),
        _ => false,
    }
}

/// A click on Sign in for this account was less than OPENING ago.
fn is_opening(clicked: Option<Instant>, now: Instant) -> bool {
    clicked.is_some_and(|t| now.saturating_duration_since(t) < OPENING)
}

impl Shell {
    /// every account that waits for a sign-in now, the open one first
    pub(crate) fn waiting_sign_ins(&self) -> Vec<Waiting> {
        let active = wants_sign_in(&self.session).then(|| {
            let (name, addr) = self.account.clone().unwrap_or_else(|| {
                let addr = if self.active_id == crate::accounts::PRIMARY {
                    self.settings.general.account.clone().unwrap_or_default()
                } else {
                    self.settings
                        .accounts
                        .iter()
                        .find(|a| a.id == self.active_id)
                        .map(|a| a.address.clone())
                        .unwrap_or_default()
                };
                (String::new(), addr)
            });
            Waiting {
                id: self.active_id.clone(),
                name: self.custom_label(&self.active_id).unwrap_or(name),
                address: addr,
            }
        });
        let others = self
            .others
            .iter()
            .filter(|o| o.id != self.active_id && wants_sign_in(&o.session))
            .map(|o| Waiting {
                id: o.id.clone(),
                name: self.custom_label(&o.id).unwrap_or_else(|| o.name.clone()),
                address: o.address.clone(),
            });
        waiting_list(active, others)
    }

    /// Sign in clicked: that account's sign-in starts again with its window in view
    /// (a closed or hidden window comes back like this). The open account restarts
    /// its own session, a background one through sign_in_again.
    pub(crate) fn sign_in_now(&mut self, id: &str, cx: &mut Context<Self>) {
        let now = Instant::now();
        if is_opening(self.sign_in_clicked.get(id).copied(), now) {
            return;
        }
        if self.still_signing_out(id, cx) {
            return;
        }
        self.sign_in_clicked.insert(id.to_owned(), now);
        if self.demo {
            // made-up accounts, no browser starts
            self.notice = Some(tr!("Demo mode, there is no account to sign in to").into());
        } else if id == self.active_id {
            tracing::info!("account {id}: sign in again, window in view");
            self.start_session_in_view(cx);
        } else {
            self.sign_in_again(id, cx);
        }
        // the button turns back from "Opening..." when the time is over
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENING).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// Sign in for this account was clicked a moment ago, it is starting.
    pub(crate) fn sign_in_opening(&self, id: &str) -> bool {
        is_opening(self.sign_in_clicked.get(id).copied(), Instant::now())
    }

    fn sign_in_button(&self, id: &str, small: bool, cx: &mut Context<Self>) -> Button {
        let opening = self.sign_in_opening(id);
        let target = id.to_owned();
        let b = Button::new(gpui::SharedString::from(format!("sign-in-{id}")))
            .label(if opening { tr!("Opening…") } else { tr!("Sign in") })
            .disabled(opening)
            .tooltip(tr!("Show the sign-in window of this account"))
            .on_click(cx.listener(move |this, _, _, cx| this.sign_in_now(&target, cx)));
        if small {
            b.xsmall().ghost()
        } else {
            b.small().primary()
        }
    }

    pub(crate) fn sign_in_banner(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let waiting: Vec<Waiting> = self
            .waiting_sign_ins()
            .into_iter()
            .filter(|w| !self.sign_in_hidden.contains(&w.id))
            .collect();
        let first = waiting.first()?;
        let ids: Vec<String> = waiting.iter().map(|w| w.id.clone()).collect();
        let title = tr!("Sign in needed for {who}", who = who_text(&first.name, &first.address));
        let max = chips_for(crate::ribbon::width());
        let more: Vec<&Waiting> = waiting.iter().skip(1).take(max).collect();
        let rest = waiting.len().saturating_sub(max + 1);
        // the window was there for 10 minutes and nobody came (a night, a meeting): it is
        // closed now, so dont send the user looking for it
        let gave_up = self
            .session_of(&first.id)
            .is_some_and(|st| !matches!(st, SessionState::NeedsSignIn));
        let hint = if more.is_empty() && gave_up {
            div().child(
                tr!("The sign-in window waited too long and closed, no mail comes in for this account. Sign in opens it again."),
            )
        } else if more.is_empty() {
            div().child(
                tr!("Finish it in the browser window that opened. Its top bar names this account too."),
            )
        } else {
            // a chip per account: its name and a small Sign in, one line, the rest counted
            let mut line = h_flex()
                .gap_2()
                .items_center()
                .overflow_hidden()
                .child(div().flex_none().child(tr!("Also waiting:")));
            for w in &more {
                let tip = gpui::SharedString::from(who_text(&w.name, &w.address));
                let target = w.id.clone();
                let opening = self.sign_in_opening(&w.id);
                line = line.child(
                    h_flex()
                        .id(gpui::SharedString::from(format!("waiting-{}", w.id)))
                        .flex_none()
                        .gap_2()
                        .px_2()
                        .items_center()
                        .border_1()
                        .rounded_full()
                        .border_color(p.accent.opacity(0.4))
                        .bg(p.surface)
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        })
                        .child(
                            div()
                                .max_w(crate::theme::spx(CHIP_NAME_W))
                                .truncate()
                                .text_color(p.text)
                                .child(chip_name(&w.name, &w.address)),
                        )
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("waiting-go-{}", w.id)))
                                .flex_none()
                                .text_color(p.accent)
                                .font_weight(FontWeight::SEMIBOLD)
                                .when(!opening, |d| d.cursor_pointer().hover(|s| s.underline()))
                                .on_click(cx.listener(move |this, _, _, cx| this.sign_in_now(&target, cx)))
                                .child(if opening { tr!("Opening…") } else { tr!("Sign in") }),
                        ),
                );
            }
            line.when(rest > 0, |l| l.child(div().flex_none().child(tr!("and {n} more", n = rest))))
        };
        Some(
            h_flex()
                .flex_none()
                .gap_3()
                .px_4()
                .py_2()
                .items_center()
                .bg(p.accent.opacity(0.12))
                .border_b_1()
                .border_color(p.accent.opacity(0.5))
                .child(div().flex_none().text_color(p.accent).child(IconName::User))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div().text_xs().text_color(p.muted).child(hint),
                        ),
                )
                .child(div().flex_none().child(self.sign_in_button(&first.id, false, cx)))
                .child(
                    Button::new("sign-in-close")
                        .icon(IconName::Close)
                        .ghost()
                        .small()
                        .tooltip(tr!("Hide this bar, Sign in stays in the account status"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sign_in_hidden.extend(ids.iter().cloned());
                            cx.notify();
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str) -> Waiting {
        Waiting {
            id: id.into(),
            name: format!("Name {id}"),
            address: format!("{id}@example.com"),
        }
    }

    #[test]
    fn name_and_address() {
        assert_eq!(who_text("Dana", "dana@x.example"), "Dana (dana@x.example)");
        assert_eq!(who_text("", "dana@x.example"), "dana@x.example");
        assert_eq!(who_text("Dana", ""), "Dana");
        assert_eq!(who_text("a@x.example", "A@x.example"), "a@x.example");
        assert_eq!(who_text(" ", " "), "a new account");
    }

    #[test]
    fn the_open_account_first_with_its_id() {
        let list = waiting_list(Some(w("primary")), vec![w("b"), w("c")]);
        let ids: Vec<&str> = list.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["primary", "b", "c"]);
        // no active one waiting: only the others, by their own ids
        let list = waiting_list(None, vec![w("b")]);
        assert_eq!(list[0].id, "b");
        assert_eq!(list[0].address, "b@example.com");
        // the open one never twice
        assert_eq!(waiting_list(Some(w("b")), vec![w("b")]).len(), 1);
    }

    #[test]
    fn chips_fit_one_line() {
        assert_eq!(chips_for(0.), MAX_SHOWN);
        assert_eq!(chips_for(1600.), 3);
        assert_eq!(chips_for(1100.), 2);
        assert_eq!(chips_for(800.), 1);
        assert_eq!(chip_name(" ", "a@example.com"), "a@example.com");
        assert_eq!(chip_name("Desk", "a@example.com"), "Desk");
    }

    #[test]
    fn a_sign_in_that_gave_up_still_waits_for_the_user() {
        assert!(wants_sign_in(&SessionState::NeedsSignIn));
        assert!(wants_sign_in(&SessionState::Failed(
            "sign-in not finished within 10 minutes".into()
        )));
        // a other stop is no sign-in matter, the status shows that one
        assert!(!wants_sign_in(&SessionState::Failed("browser not found".into())));
        assert!(!wants_sign_in(&SessionState::Idle));
        assert!(!wants_sign_in(&SessionState::Starting));
    }

    #[test]
    fn opening_only_for_a_while() {
        let now = Instant::now();
        assert!(!is_opening(None, now));
        assert!(is_opening(Some(now), now + Duration::from_secs(1)));
        assert!(!is_opening(Some(now), now + OPENING));
    }
}
