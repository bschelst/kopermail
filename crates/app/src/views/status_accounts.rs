// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The left of the status bar with more accounts: how many are connected, a dot that is
//! green when all are, and an arrow that opens the list of them with a dot each.

use lang::{tr, trn};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use outlook_core::SessionState;

use crate::state::Shell;
use crate::theme::Palette;

/// How far an account is, for its dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    Up,
    Busy,
    Down,
}

/// Ready with a token of outlook itself, or without browser tokens at all (imap). A
/// token of a side service only (loki, graph) is no sign-in to the mail yet.
fn outlook_ready(hosts: &[String]) -> bool {
    hosts.is_empty() || hosts.iter().any(|h| h.starts_with("outlook."))
}

pub(crate) fn link_of(s: &SessionState) -> Link {
    match s {
        SessionState::Ready { hosts } if outlook_ready(hosts) => Link::Up,
        SessionState::Ready { .. } => Link::Busy,
        SessionState::Starting | SessionState::OpeningSignIn | SessionState::NeedsSignIn => {
            Link::Busy
        }
        SessionState::Idle | SessionState::Failed(_) => Link::Down,
    }
}

/// The state in a few words for the row; a stop with its whole reason for the tooltip.
/// `gateway`: the name of the gateway the account signs in on, the sign-in page is there
fn state_text(s: &SessionState, gateway: Option<&str>) -> String {
    if let (SessionState::NeedsSignIn, Some(name)) = (s, gateway) {
        return waiting_on_gateway(name);
    }
    match s {
        SessionState::Ready { hosts } if outlook_ready(hosts) => tr!("Connected").into(),
        SessionState::Ready { .. } => tr!("Signing in, Outlook not ready yet").into(),
        SessionState::Starting => tr!("Starting").into(),
        SessionState::OpeningSignIn => tr!("Opening the sign-in window").into(),
        SessionState::NeedsSignIn => tr!("Waiting for sign-in").into(),
        SessionState::Idle => tr!("Not signed in").into(),
        SessionState::Failed(e) => tr!("Stopped: {why}", why = short_error(e)),
    }
}

/// The sign-in page of this account is on a gateway, so look there and not here.
pub(crate) fn waiting_on_gateway(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        tr!("Waiting for sign-in, check gateway").into()
    } else {
        tr!("Waiting for sign-in, check gateway {name}", name = name)
    }
}

/// the short form of an error keeps this many characters at most
const SHORT_ERROR: usize = 60;

/// The start of an error: its first two parts ("Gateway: the browser did not start"),
/// not the path and exit code after them, and never longer than SHORT_ERROR.
pub(crate) fn short_error(e: &str) -> String {
    let parts: Vec<&str> = e.split(": ").take(2).collect();
    let text = parts.join(": ");
    if text.chars().count() <= SHORT_ERROR {
        return text;
    }
    let cut: String = text.chars().take(SHORT_ERROR - 1).collect();
    format!("{}…", cut.trim_end())
}

/// A browser that quit right away: mostly an Edge that already runs with this profile
/// took the start over and closed ours.
fn handed_off(e: &str) -> bool {
    let e = e.to_ascii_lowercase();
    // an other exit code is a real error of the browser, its own text says what
    e.contains("browser")
        && ["exited at once", "exited (exit code 0)", "existing browser session"]
            .iter()
            .any(|t| e.contains(t))
}

/// The whole stop reason for the tooltip, with what to do when it was handed off.
pub(crate) fn full_error(e: &str) -> String {
    // these say already what to do, and it is not a Edge that you can close
    let told = e.contains("as administrator") || e.contains("can not be closed");
    if handed_off(e) && !told {
        format!(
            "{e}\n\n{}",
            tr!("Another Edge holds this profile: close it (or reboot the gateway machine), then Sign in again.")
        )
    } else {
        e.to_owned()
    }
}

/// longer than this does not fit in a small window, and a tooltip can not scroll
const TIP_MAX: usize = 900;

/// The start of a very long error, the log has all of it.
fn tip_text(text: &str) -> String {
    if text.chars().count() <= TIP_MAX {
        return text.to_owned();
    }
    let cut: String = text.chars().take(TIP_MAX).collect();
    format!("{}… {}", cut.trim_end(), tr!("(the rest is in the log)"))
}

/// A tooltip for a long text: it wraps, also in a small window or with a big zoom.
pub(crate) fn long_tooltip(
    text: gpui::SharedString,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> gpui::AnyView {
    let text = gpui::SharedString::from(tip_text(&text));
    gpui_kit::component::tooltip::Tooltip::element(move |window, _| {
        let room = window.viewport_size().width - gpui::px(56.);
        div()
            .max_w(room.min(gpui::px(560.)).max(gpui::px(160.)))
            .child(text.clone())
    })
    .build(window, cx)
}

/// What the button at the end of a row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowAction {
    SignOut,
    SignIn,
    Cancel,
    Opening,
}

impl RowAction {
    fn label(self) -> &'static str {
        match self {
            Self::SignOut => tr!("Sign out"),
            Self::SignIn => tr!("Sign in"),
            Self::Cancel => tr!("Cancel"),
            Self::Opening => tr!("Opening…"),
        }
    }
}

/// The button for a session state: connected signs out, stopped or waiting signs in,
/// starting can be stopped. Just clicked Sign in: "Opening…" and nothing to click.
pub(crate) fn row_action(s: &SessionState, opening: bool) -> RowAction {
    if opening {
        return RowAction::Opening;
    }
    match s {
        SessionState::Ready { hosts } if outlook_ready(hosts) => RowAction::SignOut,
        SessionState::Ready { .. } | SessionState::Starting | SessionState::OpeningSignIn => {
            RowAction::Cancel
        }
        SessionState::NeedsSignIn | SessionState::Idle | SessionState::Failed(_) => {
            RowAction::SignIn
        }
    }
}

fn same_as_name(r: &Row) -> bool {
    r.address.eq_ignore_ascii_case(r.name.trim())
}

/// the button column, as wide on every row
/// the name column: a long address as name plus the "open" mark fit
const NAME_W: f32 = 260.;
const ADDR_W: f32 = 280.;
const STATE_W: f32 = 240.;
/// many accounts scroll in the popup in stead of a list higher then the window
const ACCOUNTS_MAX_H: f32 = 420.;
/// a narrow window shrinks the columns to this, the button stays in view
const COL_MIN: f32 = 90.;
const ACTION_W: f32 = 84.;

fn dot(link: Link, p: &Palette) -> gpui::Div {
    let c = match link {
        Link::Up => gpui::hsla(0.36, 0.6, 0.45, 1.),
        Link::Busy => gpui::hsla(0.11, 0.85, 0.52, 1.),
        Link::Down => p.danger,
    };
    div().flex_none().size(px(8.)).rounded_full().bg(c)
}

/// In the folder pane, next to the name of an account that is not signed in: a red
/// warning. Connected shows nothing, starting has its spinner already.
pub(crate) fn signed_out_icon(s: &SessionState, p: &Palette) -> Option<gpui::AnyElement> {
    (link_of(s) == Link::Down).then(|| {
        div()
            .id("signed-out-sign")
            .flex_none()
            .text_color(p.danger)
            .child(IconName::TriangleAlert)
            // the triangle alone said nothing, the tooltip tells what is wrong
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(
                    tr!("Not signed in: no new mail comes in and changes stay on this computer"),
                )
                .build(window, cx)
            })
            .into_any_element()
    })
}

/// "3 accounts, all connected" or "2 of 3 accounts connected", with one just that one.
pub(crate) fn summary(links: &[Link]) -> String {
    let up = links.iter().filter(|l| **l == Link::Up).count();
    match (up, links.len()) {
        (_, 0) => tr!("No accounts").to_owned(),
        (1, 1) => tr!("1 account, connected").to_owned(),
        (_, 1) => tr!("1 account, not connected").to_owned(),
        (u, n) if u == n => trn!(n, "{n} account, all connected", "{n} accounts, all connected"),
        (u, n) => trn!(n, "{up} of {n} account connected", "{up} of {n} accounts connected", up = u),
    }
}

/// The worst link wins the dot of the summary.
fn overall(links: &[Link]) -> Link {
    if links.contains(&Link::Down) {
        Link::Down
    } else if links.contains(&Link::Busy) {
        Link::Busy
    } else {
        Link::Up
    }
}

struct Row {
    id: String,
    name: String,
    address: String,
    state: String,
    /// the whole stop reason, for the tooltip
    full: Option<String>,
    link: Link,
    active: bool,
    action: RowAction,
}

impl Shell {
    /// The name of the gateway this account signs in on, None: here. A gateway without
    /// a name gives a empty one
    pub(crate) fn gateway_name(&self, id: &str) -> Option<String> {
        self.settings.general.gateway_of(id).map(|g| g.name.clone())
    }

    fn account_rows(&self) -> Vec<Row> {
        self.ordered_accounts()
            .into_iter()
            .filter_map(|id| {
                let opening = self.sign_in_opening(&id);
                let full = |s: &SessionState| match s {
                    SessionState::Failed(e) => Some(full_error(e)),
                    _ => None,
                };
                if id == self.active_id {
                    return Some(Row {
                        name: self.account_name(&id),
                        address: self.active_address(),
                        state: state_text(&self.session, self.gateway_name(&id).as_deref()),
                        full: full(&self.session),
                        link: link_of(&self.session),
                        active: true,
                        action: row_action(&self.session, opening),
                        id,
                    });
                }
                let o = self.others.iter().find(|o| o.id == id)?;
                Some(Row {
                    name: self.account_name(&id),
                    address: o.address.clone(),
                    state: state_text(&o.session, self.gateway_name(&id).as_deref()),
                    full: full(&o.session),
                    link: link_of(&o.session),
                    active: false,
                    action: row_action(&o.session, opening),
                    id,
                })
            })
            .collect()
    }

    /// The left of the bar when there is more than one account, None with one.
    pub(crate) fn status_accounts(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.others.is_empty() {
            return None;
        }
        let links: Vec<Link> = self.account_rows().iter().map(|r| r.link).collect();
        let open = self.status_log.accounts_open;
        Some(
            h_flex()
                .relative()
                .flex_1()
                .min_w_0()
                .gap_2()
                .children(self.accounts_panel(p, cx))
                .child(dot(overall(&links), p))
                .child(div().truncate().text_color(p.text).child(summary(&links)))
                .child(
                    Button::new("status-accounts")
                        .icon(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronUp
                        })
                        .xsmall()
                        .ghost()
                        .tooltip(if open {
                            tr!("Hide the accounts")
                        } else {
                            tr!("All accounts")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let log = &mut this.status_log;
                            log.accounts_open = !log.accounts_open;
                            log.open = false;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The list right above the bar: every account with its dot and state.
    fn accounts_panel(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.status_log.accounts_open || self.others.is_empty() {
            return None;
        }
        let mut list = v_flex().gap_1().px_2().pt_1().pb_3();
        let rows = self.account_rows();
        // one button style: all outlined, only the first Sign in filled
        let lead = rows.iter().position(|r| r.action == RowAction::SignIn);
        // no column of empty cells when every account has its address as name
        let addr_col = rows.iter().any(|r| !same_as_name(r));
        for (i, r) in rows.into_iter().enumerate() {
            let action = self.row_button(i, &r, lead == Some(i), cx);
            let tip = gpui::SharedString::from(super::sign_in_banner::who_text(&r.name, &r.address));
            let addr_tip = gpui::SharedString::from(r.address.clone());
            // the address as name too: once is enough, the cell stays empty
            let address = if same_as_name(&r) { String::new() } else { r.address.clone() };
            let state_tip = gpui::SharedString::from(r.full.clone().unwrap_or_else(|| r.state.clone()));
            let hover = p.raised;
            // dot, name, the button, then address and state (the button at the end
            // was still to far away on a wide window)
            list = list.child(
                h_flex()
                    .id(("acct-row", i))
                    .gap_3()
                    .px_2()
                    .rounded_sm()
                    .items_center()
                    .text_sm()
                    .hover(move |s| s.bg(hover))
                    .child(dot(r.link, p))
                    .child(
                        h_flex()
                            .id(("acct-name", i))
                            .w(crate::theme::spx(NAME_W))
                            .flex_shrink_1()
                            .min_w(px(COL_MIN))
                            .gap_2()
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                            })
                            .child(div().min_w_0().truncate().text_color(p.text).child(r.name))
                            // the open one gets a small mark, no "(op..." cut off any more
                            .when(r.active, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px_1p5()
                                        .text_xs()
                                        .border_1()
                                        .rounded_sm()
                                        .border_color(p.accent.opacity(0.5))
                                        .text_color(p.accent)
                                        .child(tr!("open")),
                                )
                            }),
                    )
                    // the button right after the name, the user looks there first
                    .child(div().flex_none().w(crate::theme::spx(ACTION_W)).child(action))
                    .when(addr_col, |row| row.child(
                        div()
                            .id(("acct-addr", i))
                            .w(crate::theme::spx(ADDR_W))
                            .flex_shrink_1()
                            .min_w(px(COL_MIN))
                            .truncate()
                            .text_color(p.muted)
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(addr_tip.clone()).build(window, cx)
                            })
                            .child(address),
                    ))
                    .child(
                        div()
                            .id(("acct-state", i))
                            .w(crate::theme::spx(STATE_W))
                            .flex_shrink_1()
                            .min_w(px(COL_MIN))
                            .truncate()
                            .text_color(if r.link == Link::Down {
                                p.danger
                            } else {
                                p.muted
                            })
                            .child(r.state)
                            .tooltip(move |window, cx| {
                                long_tooltip(state_tip.clone(), window, cx)
                            }),
                    )
            );
        }
        let body = div()
            .id("accounts-panel")
            .max_h(px(ACCOUNTS_MAX_H))
            .overflow_y_scroll()
            .child(list)
            .into_any_element();
        Some(super::status_log::popup_above(true, tr!("Accounts"), "accounts-close", body, p, cx, |s| {
            s.status_log.accounts_open = false
        }))
    }
}

impl Shell {
    /// The address of the open account, also before its name came from the server.
    pub(crate) fn active_address(&self) -> String {
        if let Some((_, a)) = self.account.as_ref().filter(|a| !a.1.is_empty()) {
            return a.clone();
        }
        if self.active_id == crate::accounts::PRIMARY {
            self.settings.general.account.clone().unwrap_or_default()
        } else {
            self.settings
                .accounts
                .iter()
                .find(|a| a.id == self.active_id)
                .map(|a| a.address.clone())
                .unwrap_or_default()
        }
    }

    fn row_button(&self, i: usize, r: &Row, lead: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id = r.id.clone();
        let action = r.action;
        Button::new(("acct-action", i))
            .label(action.label())
            .xsmall()
            .w_full()
            .map(|b| if lead { b.primary() } else { b.outline() })
            .disabled(action == RowAction::Opening)
            .on_click(cx.listener(move |this, _, _, cx| {
                match action {
                    RowAction::SignIn => this.sign_in_now(&id, cx),
                    RowAction::SignOut => this.sign_out_any(&id, cx),
                    RowAction::Cancel => this.cancel_session(&id, cx),
                    RowAction::Opening => {}
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// Sign out from the panel: a background account by its own path, the open one
    /// stops its session and forgets its sign-in too. Asks first.
    fn sign_out_any(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.demo {
            // made-up accounts: nothing on disk to forget
            self.notice = Some(tr!("Demo mode, there is no account to sign out of").into());
            return;
        }
        if id != self.active_id {
            return self.sign_out_other(id, cx);
        }
        let who = self.account_name(id);
        self.ask(
            tr!("Sign out of {who}?", who = who),
            tr!("This forgets the sign-in of this account on this computer. Signing in again can \
             ask for your password and a second factor (code or app)."),
            tr!("Sign out"),
            true,
            |s, cx| {
                s.stop_session();
                let (id, profile) = (s.active_id.clone(), s.paths.profile.clone());
                s.forget_sign_in(&id, profile, cx);
                cx.notify();
            },
            cx,
        );
    }

    /// Stop a session that is still starting (its window can not be raised from here).
    fn cancel_session(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_id {
            if !self.demo {
                self.stop_session();
            }
        } else if let Some(o) = self.others.iter_mut().find(|o| o.id == id) {
            if let Some(t) = o.task.take() {
                t.abort();
            }
            o.pump = None;
            o.handle = None;
            o.session = SessionState::Idle;
        }
        tracing::info!("account {id}: start stopped");
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_on_a_gateway_says_where_to_look() {
        let s = SessionState::NeedsSignIn;
        assert_eq!(state_text(&s, None), "Waiting for sign-in");
        assert_eq!(state_text(&s, Some("")), "Waiting for sign-in, check gateway");
        assert_eq!(
            state_text(&s, Some(" Phone ")),
            "Waiting for sign-in, check gateway Phone"
        );
        // the other states stay the same on a gateway
        assert_eq!(state_text(&SessionState::Starting, Some("Phone")), "Starting");
    }

    #[test]
    fn one_button_per_state() {
        let up = SessionState::Ready { hosts: vec![] };
        assert_eq!(row_action(&up, false), RowAction::SignOut);
        assert_eq!(row_action(&SessionState::Starting, false), RowAction::Cancel);
        assert_eq!(row_action(&SessionState::OpeningSignIn, false), RowAction::Cancel);
        assert_eq!(row_action(&SessionState::NeedsSignIn, false), RowAction::SignIn);
        assert_eq!(row_action(&SessionState::Idle, false), RowAction::SignIn);
        assert_eq!(row_action(&SessionState::Failed("x".into()), false), RowAction::SignIn);
        assert_eq!(row_action(&SessionState::Idle, true), RowAction::Opening);
    }

    #[test]
    fn errors_short_in_the_row_whole_in_the_tip() {
        let e = "Gateway: the browser did not start: browser C:\\Program Files (x86)\\Microsoft\\Edge\\msedge.exe exited (exit code 0)";
        assert_eq!(short_error(e), "Gateway: the browser did not start");
        assert!(full_error(e).contains("Another Edge holds this profile"));
        assert_eq!(full_error("no network"), "no network");
        let broken = "browser /usr/bin/chromium exited (exit status: 1): cannot open display";
        assert_eq!(full_error(broken), broken);
        assert_eq!(tip_text("short"), "short");
        let big = tip_text(&"y ".repeat(2000));
        assert!(big.chars().count() < TIP_MAX + 40 && big.ends_with("in the log)"));
        let admin = "runs as administrator: start it as a normal user: browser msedge.exe exited at once";
        assert_eq!(full_error(admin), admin);
        let long = "x".repeat(200);
        let s = short_error(&long);
        assert!(s.chars().count() <= SHORT_ERROR && s.ends_with('…'));
    }

    #[test]
    fn the_summary_counts_the_connected_ones() {
        assert_eq!(summary(&[Link::Up, Link::Up]), "2 accounts, all connected");
        assert_eq!(summary(&[Link::Up]), "1 account, connected");
        assert_eq!(summary(&[Link::Down]), "1 account, not connected");
        assert_eq!(summary(&[]), "No accounts");
        assert_eq!(
            summary(&[Link::Up, Link::Down, Link::Busy]),
            "1 of 3 accounts connected"
        );
        assert_eq!(overall(&[Link::Up, Link::Busy]), Link::Busy);
        assert_eq!(overall(&[Link::Busy, Link::Down]), Link::Down);
        assert_eq!(link_of(&SessionState::Starting), Link::Busy);
        let side = SessionState::Ready {
            hosts: vec!["loki.delve.office.com".into(), "graph.microsoft.com".into()],
        };
        assert_eq!(link_of(&side), Link::Busy, "a side token is no sign-in");
        let mail = SessionState::Ready {
            hosts: vec!["outlook.cloud.microsoft.mcas.ms".into()],
        };
        assert_eq!(link_of(&mail), Link::Up);
        assert_eq!(
            link_of(&SessionState::Ready { hosts: vec![] }),
            Link::Up,
            "imap"
        );
    }
}
