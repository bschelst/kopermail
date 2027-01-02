// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The status bar keeps one line: the latest message. The arrow next to it opens a panel
//! right above the bar with the messages of late (cleanup, sync, errors), newest on top.

use lang::tr;
use std::collections::VecDeque;

use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::{Shell, View};
use crate::sync::SyncStatus;
use crate::theme::Palette;

/// messages kept, the oldest go
const MAX_LINES: usize = 50;
/// the panel grows up to this, then it scrolls
const PANEL_MAX_H: f32 = 260.;
/// the messages popup: wide enough for a sync line, not the whole window
const PANEL_W: f32 = 620.;
/// a new message stays this long in the bar, after that only in the list
pub(crate) const SHOW_FOR: std::time::Duration = std::time::Duration::from_secs(8);

pub(crate) struct Line {
    /// unix seconds
    at: i64,
    /// the account it is about, for a notice the one that was open when it came
    account: String,
    text: String,
    problem: bool,
    /// the raw error behind a plain line, only in the list
    detail: Option<String>,
}

#[derive(Default)]
pub(crate) struct StatusLog {
    lines: VecDeque<Line>,
    /// what was last taken from the notice and the sync, to see a new one
    last_notice: Option<String>,
    last_sync: Option<String>,
    /// the session error that was last logged, so it goes only once in the log
    last_session: Option<String>,
    /// the details for the next notice, see `detail`
    detail_next: Option<String>,
    /// a problem stays in the bar until the user closes it, a info line goes after SHOW_FOR
    sticky: Option<String>,
    /// the account of that problem: a good sync of a other account leaves it
    sticky_account: String,
    pub(crate) open: bool,
    /// when the latest line came and in which module, the bar shows it only a short
    /// while and not in an other module
    shown_at: Option<std::time::Instant>,
    shown_view: Option<View>,
    /// `say` was used since the last frame, the bar shows its line (again)
    said: bool,
    /// the list of the accounts, see status_accounts.rs
    pub(crate) accounts_open: bool,
}

impl StatusLog {
    /// The raw error that belongs with the notice set right after this. The bar shows the
    /// plain notice, the list shows this under it. Call it before setting the notice.
    pub(crate) fn detail(&mut self, detail: impl Into<String>) {
        self.detail_next = Some(detail.into());
    }

    /// A line about one account, also when that is not the open one. The same text again
    /// comes back in the bar, a notice does not do that.
    pub(crate) fn say(&mut self, account: String, text: String) {
        tracing::debug!("shown to the user: {text}");
        self.push(account, text.clone(), false, None);
        if let Some(l) = self.lines.back_mut().filter(|l| l.text == text) {
            l.at = chrono::Utc::now().timestamp();
        }
        self.said = true;
    }

    /// What a problem was about is solved: the red line that starts with this goes. In the
    /// list it stays.
    pub(crate) fn solved(&mut self, start: &str) {
        if self.sticky.as_deref().is_some_and(|s| says(s, start)) {
            self.sticky = None;
        }
    }

    /// A problem for the list only, the bar keeps what it had.
    fn push_quiet(&mut self, account: String, text: String) {
        let kept = (self.sticky.take(), self.sticky_account.clone());
        self.push(account, text, true, None);
        (self.sticky, self.sticky_account) = kept;
    }

    fn push(&mut self, account: String, text: String, problem: bool, detail: Option<String>) {
        let text = readable(&text);
        if problem {
            self.sticky = Some(text.clone());
            self.sticky_account = account.clone();
        } else if says(&text, "Synced")
            && self.sticky_account == account
            && self.sticky.as_deref().is_some_and(|s| says(s, "Sync failed"))
        {
            // the sync works again, its old error does not need to hang there
            self.sticky = None;
        }
        if self.lines.back().is_some_and(|l| l.text == text) {
            return;
        }
        if self.lines.len() >= MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(Line {
            at: chrono::Utc::now().timestamp(),
            account,
            text,
            problem,
            detail: detail.map(|d| readable(&d)).filter(|d| !d.trim().is_empty()),
        });
    }
}

/// The sync only failed because the session stopped or starts again. The bar tells that
/// already in plain words.
fn no_session(s: &SyncStatus) -> bool {
    matches!(s, SyncStatus::Failed(e) if e.ends_with("the session is not running"))
}

/// Does this line start with these english words, also when it is shown in an other
/// language.
fn says(text: &str, start: &str) -> bool {
    text.starts_with(start) || lang::source(text).is_some_and(|k| k.starts_with(start))
}

/// A server error as it comes ("... gave http 403: {"error":{"code":"X","message":"Y"...")
/// shortened to what a person reads: the part before the json and its message.
fn readable(text: &str) -> String {
    let Some(json_at) = text.find(": {\"error\"") else {
        return text.to_owned();
    };
    let head = &text[..json_at];
    let message = text[json_at..]
        .split("\"message\":\"")
        .nth(1)
        .and_then(|m| m.split('"').next())
        .filter(|m| !m.is_empty());
    // "Marking read failed: /api/beta/me/messages/:id gave http 403" -> no path
    let head = match (head.find(": /"), head.rfind(" gave http ")) {
        (Some(a), Some(b)) if a < b => format!("{}: {}", &head[..a], &head[b + " gave ".len()..]),
        _ => head.to_owned(),
    };
    match message {
        Some(m) => format!("{head}: {m}"),
        None => head,
    }
}

/// The latest line still belongs in the bar: it is fresh and the module is the same.
fn still_shown(
    at: Option<std::time::Instant>,
    now: std::time::Instant,
    then: Option<View>,
    view: View,
) -> bool {
    at.is_some_and(|at| now.saturating_duration_since(at) < SHOW_FOR) && then == Some(view)
}

/// The text of a sync outcome for the list, None while it runs or did not run.
fn sync_line(s: &SyncStatus) -> Option<(String, bool)> {
    match s {
        SyncStatus::Done(t) => Some((tr!("Synced: {t}", t = t), false)),
        SyncStatus::Failed(e) => Some((tr!("Sync failed: {e}", e = e), true)),
        SyncStatus::Idle | SyncStatus::Running => None,
    }
}

impl Shell {
    /// A new notice or sync outcome since the last frame goes into the list. True when
    /// one came, the caller then redraws after SHOW_FOR to take it from the bar.
    pub(crate) fn record_status(&mut self) -> bool {
        let account = self.account_name(&self.active_id);
        let view = self.view;
        let log = &mut self.status_log;
        let before = log.lines.back().map(|l| (l.at, l.text.clone()));
        // taken every frame, a detail without a new notice may not stick to a later one
        let detail = log.detail_next.take();
        if self.notice != log.last_notice {
            log.last_notice = self.notice.clone();
            if let Some(n) = &self.notice {
                let problem = super::shell::is_problem(n);
                // a error on screen goes in the log too, many places only set the
                // notice and with full logging on the log still had nothing of it.
                // Only on debug: a notice can carry a subject or a file name, those
                // stay out of the normal log. The file log masks addresses by itself
                tracing::debug!(problem, "shown to the user: {n}");
                log.push(account.clone(), n.clone(), problem, detail);
            }
        }
        let sync = sync_line(&self.sync);
        let text = sync.as_ref().map(|(t, _)| t.clone());
        if text != log.last_sync {
            log.last_sync = text;
            if let Some((t, problem)) = sync {
                if no_session(&self.sync) {
                    log.push_quiet(account, t);
                } else {
                    log.push(account, t, problem, None);
                }
            }
        }
        // the status bar shows a stopped session only in plain words, the why goes
        // in the log here, once per error
        let session_error = match &self.session {
            outlook_core::SessionState::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if session_error != log.last_session {
            if let Some(e) = &session_error {
                tracing::warn!("session stopped: {}", crate::actions::log_safe(e));
                tracing::debug!("session stopped: {e}");
            }
            log.last_session = session_error;
        }
        let said = std::mem::take(&mut log.said);
        let fresh = said || log.lines.back().map(|l| (l.at, l.text.clone())) != before;
        if fresh {
            log.shown_at = Some(std::time::Instant::now());
            log.shown_view = Some(view);
        }
        fresh
    }

    /// The right part of the status bar: the latest message (or that a sync runs) and the
    /// arrow that opens the list.
    pub(crate) fn status_latest(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut out = Vec::new();
        let log = &self.status_log;
        let now = std::time::Instant::now();
        // a fresh info line goes for its few seconds over a kept problem, a problem
        // line itself only shows as long as it is not closed
        let fresh_info = log
            .lines
            .back()
            .filter(|l| !l.problem && still_shown(log.shown_at, now, log.shown_view, self.view));
        let (text, color, closable) = match (fresh_info, &log.sticky) {
            (Some(l), _) => (l.text.clone(), p.muted, false),
            (None, Some(s)) => (s.clone(), p.danger, true),
            (None, None) => (String::new(), p.muted, false),
        };
        if self.sync == SyncStatus::Running {
            out.push(div().text_color(p.muted).child(tr!("Syncing...")).into_any_element());
        }
        if !text.is_empty() {
            out.push(
                div()
                    .id("status-latest")
                    .max_w(crate::theme::spx(640.))
                    .truncate()
                    .text_color(color)
                    // a click opens the list, the details of a error are there
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.status_log.open = true;
                        this.status_log.accounts_open = false;
                        cx.notify();
                    }))
                    .child(text)
                    .into_any_element(),
            );
        }
        if closable {
            out.push(
                Button::new("status-dismiss")
                    .icon(IconName::Close)
                    .xsmall()
                    .ghost()
                    .tooltip(tr!("Dismiss"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.status_log.sticky = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if !self.status_log.lines.is_empty() {
            let open = self.status_log.open;
            out.push(
                div()
                    .relative()
                    .child(
                Button::new("status-log")
                    .icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronUp
                    })
                    .xsmall()
                    .ghost()
                    .tooltip(if open {
                        tr!("Hide the messages")
                    } else {
                        tr!("The messages of late")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.status_log.open = !this.status_log.open;
                        this.status_log.accounts_open = false;
                        cx.notify();
                    })),
                    )
                    .children(self.status_panel(p, cx))
                    .into_any_element(),
            );
        }
        out
    }

    /// The panel right above the status bar: the messages, newest on top, with their time.
    fn status_panel(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.status_log.open || self.status_log.lines.is_empty() {
            return None;
        }
        let fmt = self.settings.regional.day_and_time();
        let mut list = v_flex().gap_0p5().px_4().pt_1().pb_3();
        for l in self.status_log.lines.iter().rev() {
            // time, account, message in columns; a long message wraps under itself
            list = list.child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .py_0p5()
                    .text_sm()
                    .child(
                        div()
                            .w(crate::theme::spx(64.))
                            .flex_none()
                            .text_color(p.muted)
                            .child(crate::views::list::short_date(l.at, fmt)),
                    )
                    .child(
                        div()
                            .w(crate::theme::spx(110.))
                            .flex_none()
                            .truncate()
                            .text_color(p.muted)
                            .child(l.account.clone()),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(if l.problem { p.danger } else { p.text })
                                    .child(l.text.clone()),
                            )
                            // the technical reason, small under the plain line
                            .children(l.detail.clone().map(|d| {
                                div().text_xs().text_color(p.muted).child(d)
                            })),
                    ),
            );
        }
        let body = div()
            .id("status-panel")
            .w(crate::theme::spx(PANEL_W))
            .max_h(px(PANEL_MAX_H))
            .overflow_y_scroll()
            .child(list)
            .into_any_element();
        Some(popup_above(false, tr!("Messages"), "status-close", body, p, cx, |s| {
            s.status_log.open = false
        }))
    }
}

/// The arrow down in the top right corner of a panel above the status bar: closes it.
/// A card that floats right above the status bar, grown up from the button that opened
/// it (`left`: its left corner at the button, else its right corner). It stays in the
/// window and lies over the mail in stead of pushing the window content up.
pub(crate) fn popup_above(
    left: bool,
    title: &'static str,
    close_id: &'static str,
    body: gpui::AnyElement,
    p: &Palette,
    cx: &mut Context<Shell>,
    close: fn(&mut Shell),
) -> gpui::AnyElement {
    let card = v_flex()
        .id(title)
        .occlude()
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .rounded_lg()
        .shadow_lg()
        .text_sm()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .pl_4()
                .pr_2()
                .pt_2()
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.text).child(title))
                .child(
                    Button::new(close_id)
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Close"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            close(this);
                            cx.notify();
                        })),
                ),
        )
        .child(body);
    let corner = if left { gpui::Anchor::BottomLeft } else { gpui::Anchor::BottomRight };
    // a spot without size on the top corner of the button, the card hangs above it
    let spot = div().absolute().top_0();
    let spot = if left { spot.left_0() } else { spot.right_0() };
    spot.child(
        gpui::deferred(
            gpui::anchored()
                .anchor(corner)
                .offset(gpui::point(px(0.), px(-6.)))
                .snap_to_window_with_margin(px(8.))
                .child(card),
        )
        .with_priority(1),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sync_without_session_is_only_in_the_list() {
        let gone = SyncStatus::Failed("cannot list mail folders: the session is not running".into());
        assert!(no_session(&gone));
        assert!(!no_session(&SyncStatus::Failed("cannot list mail folders: http 500".into())));
        assert!(!no_session(&SyncStatus::Running));
        let mut log = StatusLog::default();
        log.push_quiet("A".into(), "Sync failed: the session is not running".into());
        assert_eq!(log.sticky, None);
        assert!(log.lines.back().is_some_and(|l| l.problem));
        // an other problem that was there stays in the bar
        log.push("B".into(), "Sending failed: timeout".into(), true, None);
        log.push_quiet("A".into(), "Sync failed: the session is not running".into());
        assert_eq!(log.sticky.as_deref(), Some("Sending failed: timeout"));
        assert_eq!(log.sticky_account, "B");
    }

    #[test]
    fn the_list_keeps_new_lines_once_and_drops_the_oldest() {
        let mut log = StatusLog::default();
        log.push("A".into(), "Synced: 3 folders".into(), false, None);
        log.push("A".into(), "Synced: 3 folders".into(), false, None);
        assert_eq!(
            log.lines.len(),
            1,
            "the same line twice in a row is kept once"
        );
        for i in 0..MAX_LINES + 5 {
            log.push("A".into(), format!("line {i}"), false, None);
        }
        assert_eq!(log.lines.len(), MAX_LINES);
        assert_eq!(log.lines.back().map(|l| l.text.as_str()), Some("line 54"));
        assert!(sync_line(&SyncStatus::Running).is_none());
        let raw = "Marking read failed: /api/beta/me/messages/:id gave http 403: {\"error\":{\"code\":\"ErrorAccessDenied\",\"message\":\"Access is denied. Check credentials and try again.\"}}";
        assert_eq!(
            readable(raw),
            "Marking read failed: http 403: Access is denied. Check credentials and try again."
        );
        assert_eq!(readable("Synced: 3 folders"), "Synced: 3 folders");
        assert_eq!(
            sync_line(&SyncStatus::Failed("x".into())).map(|s| s.1),
            Some(true)
        );
    }

    #[test]
    fn a_line_about_one_account_comes_back_with_the_same_text() {
        let mut log = StatusLog::default();
        log.say("B".into(), "leave it open".into());
        assert!(std::mem::take(&mut log.said));
        assert_eq!(log.lines.back().map(|l| l.account.as_str()), Some("B"));
        // some hours later the same again
        log.lines.back_mut().unwrap().at = 0;
        log.say("B".into(), "leave it open".into());
        assert!(log.said, "the bar shows it again");
        assert_eq!(log.lines.len(), 1);
        assert!(log.lines.back().unwrap().at > 0, "with the time of now");
    }

    #[test]
    fn a_problem_stays_until_closed_and_a_good_sync_clears_its_error() {
        let mut log = StatusLog::default();
        log.push("A".into(), "Moving the folder did not work".into(), true, Some("http 500".into()));
        assert_eq!(log.sticky.as_deref(), Some("Moving the folder did not work"));
        assert_eq!(log.lines.back().and_then(|l| l.detail.as_deref()), Some("http 500"));
        log.push("A".into(), "Sent".into(), false, None);
        assert!(log.sticky.is_some(), "a info line does not take the problem away");
        log.push("A".into(), "Sync failed: timeout".into(), true, None);
        log.push("B".into(), "Synced: 1 folder".into(), false, None);
        assert!(log.sticky.is_some(), "a other account its sync leaves the error of A");
        log.push("A".into(), "Synced: 3 folders".into(), false, None);
        assert!(log.sticky.is_none());
    }

    #[test]
    fn a_solved_problem_leaves_the_bar_and_no_other_one() {
        let mut log = StatusLog::default();
        log.push("A".into(), "A draft was not saved: http 403".into(), true, None);
        log.solved("Sync failed");
        assert!(log.sticky.is_some(), "an other problem stays");
        log.solved("A draft was not saved");
        assert!(log.sticky.is_none());
        assert_eq!(log.lines.len(), 1, "the list still has it");
    }

    #[test]
    fn a_message_leaves_the_bar_after_a_while_or_in_an_other_module() {
        let at = std::time::Instant::now();
        let mail = Some(View::Mail);
        assert!(still_shown(Some(at), at, mail, View::Mail));
        assert!(still_shown(Some(at), at + SHOW_FOR / 2, mail, View::Mail));
        assert!(!still_shown(Some(at), at + SHOW_FOR, mail, View::Mail));
        assert!(!still_shown(Some(at), at, mail, View::Calendar));
        assert!(!still_shown(None, at, mail, View::Mail));
    }
}
