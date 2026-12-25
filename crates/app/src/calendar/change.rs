// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Answer, remove and delete: what goes to the server.

use super::*;

/// What a delete does with an event, by who you are in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoveKind {
    /// your own meeting, the attendees get a cancellation
    Cancel,
    /// your own event without people, it just goes
    Own,
    /// the organizer cancelled it, only the leftover goes
    Cancelled,
    /// an invite of someone else, the organizer is not told
    Invite,
}

impl RemoveKind {
    pub(crate) fn of(e: &Event) -> Self {
        if e.is_cancelled {
            Self::Cancelled
        } else if e.is_organizer && !e.can_answer() {
            if e.attendees.is_empty() {
                Self::Own
            } else {
                Self::Cancel
            }
        } else {
            Self::Invite
        }
    }

    /// the text on the button in the panel and the menu
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel meeting",
            Self::Own => "Delete",
            Self::Cancelled => "Remove from calendar",
            Self::Invite => "Remove",
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel this meeting?",
            Self::Own => "Delete this event?",
            Self::Cancelled => "Remove this cancelled meeting?",
            Self::Invite => "Remove this event?",
        }
    }

    pub(super) fn text(self) -> &'static str {
        match self {
            Self::Cancel => "The attendees get a cancellation.",
            Self::Own => "It goes from your calendar.",
            Self::Cancelled => "It was cancelled by the organizer, it goes from your calendar.",
            Self::Invite => "It goes from your calendar, the organizer gets no answer.",
        }
    }

    pub(super) fn notice(self, scope: Scope) -> &'static str {
        match (self, scope) {
            (Self::Cancel, Scope::This) => "Meeting cancelled",
            (Self::Cancel, Scope::Series) => "Cancelled the series",
            (Self::Own, Scope::This) => "Deleted",
            (Self::Own, Scope::Series) => "Deleted the series",
            (_, Scope::This) => "Removed from your calendar",
            (_, Scope::Series) => "Removed the series from your calendar",
        }
    }
}

pub(super) fn answer_notice(answer: Response, scope: Scope) -> &'static str {
    match (answer, scope) {
        (Response::Accepted, Scope::This) => "Accepted",
        (Response::Accepted, Scope::Series) => "Accepted the series",
        (Response::TentativelyAccepted, Scope::This) => "Answered tentative",
        (Response::TentativelyAccepted, Scope::Series) => "Answered tentative for the series",
        (_, Scope::This) => "Declined",
        (_, Scope::Series) => "Declined the series",
    }
}

impl Shell {
    /// Switch one calendar on or off in "My calendars".
    /// A new calendar of your own: its name, then made on the server.
    pub fn ask_new_calendar(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.needs_account("New calendar", cx) {
            return;
        }
        self.ask_text(
            "New calendar",
            "It shows under My calendars, also in Outlook on the web.",
            "Name of the calendar",
            "Make calendar",
            |s, name, cx| {
                s.server(
                    "Making the calendar",
                    move |h| async move { mail::calendar::create_calendar(&h, &name).await },
                    |shell, c: mail::calendar::Calendar, cx| {
                        shell.notice = Some(format!("Calendar \"{}\" made", c.name));
                        shell.load_calendar(true, cx);
                    },
                    cx,
                );
            },
            window,
            cx,
        );
    }

    /// Remove an own calendar, after a question: its events go with it.
    pub fn ask_remove_calendar(&mut self, c: mail::calendar::Calendar, cx: &mut Context<Self>) {
        let name = c.name.clone();
        self.ask(
            format!("Remove the calendar \"{name}\"?"),
            "All its events go too, also in Outlook on the web.",
            "Remove",
            true,
            move |s, cx| {
                s.server(
                    "Removing the calendar",
                    move |h| async move { mail::calendar::delete_calendar(&h, &c).await },
                    |shell, _, cx| {
                        shell.notice = Some("Calendar removed".into());
                        shell.load_calendar(true, cx);
                    },
                    cx,
                );
            },
            cx,
        );
        cx.notify();
    }

    /// The session that owns an event: the other account for an acct: calendar, else the
    /// open one. None when that account is not signed in.
    pub(crate) fn event_handle(&self, calendar_id: &str) -> Option<SessionHandle> {
        match foreign_account(calendar_id) {
            Some(acct) => self.handle_for(acct),
            None => self.handle.clone(),
        }
    }

    /// A server call for an event, trough the session of its own account. Without that
    /// session only a notice, we never fall back on the open account.
    pub(crate) fn cal_server<T, Fut>(
        &mut self,
        calendar_id: &str,
        what: &'static str,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        if self.demo {
            return;
        }
        let Some(handle) = self.event_handle(calendar_id) else {
            self.no_event_session(calendar_id, what);
            return;
        };
        self.server_via(handle, what, make, then, cx);
    }

    /// The notice when the account of an event has no session.
    pub(crate) fn no_event_session(&mut self, calendar_id: &str, what: &str) {
        self.notice = Some(match foreign_account(calendar_id) {
            Some(acct) => format!("Sign in to {} first", self.account_name(acct)),
            None if self.no_account() => format!("{what}: add an account first"),
            None => format!("{what}: not sent to the server, sign in first"),
        });
    }

    /// Accept, maybe or decline an invite. The organizer gets the answer.
    pub fn cal_respond(
        &mut self,
        id: String,
        calendar_id: &str,
        answer: Response,
        cx: &mut Context<Self>,
    ) {
        self.cal_respond_in(id, calendar_id, answer, Scope::This, cx);
    }

    fn cal_respond_in(
        &mut self,
        id: String,
        calendar_id: &str,
        answer: Response,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            // no server in the demo, change it here so the click does something visible
            let all = self
                .cal
                .all
                .iter()
                .map(|e| {
                    let mut e = e.clone();
                    if demo_hit(&e, &id, scope) {
                        e.response = answer;
                    }
                    e
                })
                .collect();
            self.cal.all = all;
            self.cal.apply_filter();
            self.notice = Some(format!("{} (demo, only on this screen)", answer_notice(answer, scope)));
            cx.notify();
            return;
        }
        self.cal_server(
            calendar_id,
            "Answering the invite",
            move |h| async move { mail::calendar::respond(&h, &id, answer, "", true).await },
            move |shell, _, cx| {
                shell.notice = Some(answer_notice(answer, scope).into());
                shell.load_calendar(true, cx);
            },
            cx,
        );
    }

    /// Answer from the panel or the menu. A meeting of a series asks first: only this
    /// one or the whole series.
    pub fn cal_answer(&mut self, e: &Event, answer: Response, cx: &mut Context<Self>) {
        let cal = e.calendar_id.clone();
        let this_id = e.id.clone();
        let Some(series_id) = e
            .target_id(Scope::Series)
            .filter(|_| e.in_series())
            .map(str::to_owned)
        else {
            self.cal_respond(this_id, &cal, answer, cx);
            return;
        };
        let verb = match answer {
            Response::Accepted => "Accept",
            Response::TentativelyAccepted => "Tentative",
            _ => "Decline",
        };
        self.ask_choice(
            format!("{verb}: this event or the series?"),
            "This meeting repeats. Answer only this one, or all events in the series?",
            "This event",
            "All events in the series",
            false,
            move |s, series, cx| {
                let (id, scope) = if series {
                    (series_id.clone(), Scope::Series)
                } else {
                    (this_id.clone(), Scope::This)
                };
                s.cal_respond_in(id, &cal, answer, scope, cx)
            },
            cx,
        );
    }

    /// Delete an own meeting (the attendees get a cancel), or remove an invite or a
    /// cancelled meeting from the calendar. Always asked first, for a series with the
    /// choice this one or all.
    pub fn cal_delete(&mut self, e: &Event, cx: &mut Context<Self>) {
        let what = RemoveKind::of(e);
        let cal = e.calendar_id.clone();
        let this_id = e.id.clone();
        let series_id = e
            .target_id(Scope::Series)
            .filter(|_| e.in_series())
            .map(str::to_owned);
        let Some(series_id) = series_id else {
            self.ask(
                what.title(),
                what.text(),
                what.label(),
                true,
                move |s, cx| s.cal_remove_now(this_id, cal, what, Scope::This, cx),
                cx,
            );
            return;
        };
        self.ask_choice(
            what.title(),
            format!("{} This meeting repeats.", what.text()),
            "This event",
            "All events in the series",
            true,
            move |s, series, cx| {
                let (id, scope) = if series {
                    (series_id.clone(), Scope::Series)
                } else {
                    (this_id.clone(), Scope::This)
                };
                s.cal_remove_now(id, cal.clone(), what, scope, cx)
            },
            cx,
        );
    }

    fn cal_remove_now(
        &mut self,
        id: String,
        calendar_id: String,
        what: RemoveKind,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        self.cal.open = None;
        if crate::caldav::is_dav(&calendar_id) {
            self.dav_remove_event(id, scope, cx);
            return;
        }
        if self.demo {
            let all = self
                .cal
                .all
                .iter()
                .filter(|e| !demo_hit(e, &id, scope))
                .cloned()
                .collect();
            self.cal.all = all;
            self.cal.apply_filter();
            self.notice = Some(format!("{} (demo, only on this screen)", what.notice(scope)));
            cx.notify();
            return;
        }
        self.cal_server(
            &calendar_id,
            "Removing the event",
            move |h| async move {
                if what == RemoveKind::Cancel {
                    // cancel tells the attendees, a lone event just goes
                    match mail::calendar::cancel_event(&h, &id, "").await {
                        Ok(()) => Ok(()),
                        Err(_) => mail::calendar::delete_event(&h, &id).await,
                    }
                } else {
                    mail::calendar::delete_event(&h, &id).await
                }
            },
            move |shell, _, cx| {
                shell.notice = Some(what.notice(scope).into());
                shell.load_calendar(true, cx);
            },
            cx,
        );
    }
}
