// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Open the calendar, load its days and walk through them.

use lang::tr;
use super::*;

impl Shell {
    pub fn open_calendar(&mut self, cx: &mut Context<Self>) {
        self.view = crate::state::View::Calendar;
        // the view of last time, once per run (and after a switch of account)
        if !self.cal.mode_restored {
            self.cal.mode_restored = true;
            self.cal.mode = CalMode::from_name(&self.settings.general.calendar_view);
        }
        // imap and pop have no calendars on the server, asking gave a "not available" error
        if self.cal.calendars.is_empty()
            && self.handle.is_some()
            && !self.kind_of(&self.active_id).is_mail_server()
        {
            self.server(
                tr!("Loading the calendars"),
                |h| async move { mail::calendar::calendars(&h).await },
                |shell, list, cx| {
                    // a long list: the first ones on, the rest off until picked
                    shell.cal.hidden = list
                        .iter()
                        .skip(CALENDARS_ON_AT_FIRST)
                        .map(|c| c.id.clone())
                        .collect();
                    shell.cal.calendars = list;
                    shell.load_calendar(true, cx);
                },
                cx,
            );
        }
        self.load_calendar(false, cx);
        cx.notify();
    }

    /// Load the events of the range on screen, unless they are there already.
    pub fn load_calendar(&mut self, force: bool, cx: &mut Context<Self>) {
        // the work days can have changed in the settings
        let wd = &self.settings.general.work_days;
        self.cal.work_span = wd.iter().min().zip(wd.iter().max()).map(|(a, b)| (*a, *b));
        let (first, last) = self.cal.days();
        let start = local_midnight(first);
        let end = local_midnight(last + Days::days(1));
        if !force && self.cal.loaded == Some((start, end)) {
            return;
        }
        // the caldav calendars come from the local copy, right away
        self.dav_fill_calendar(start, end);
        // the calendars that are on, or the default one while the list is not there
        let ids: Vec<Option<String>> = if self.cal.calendars.is_empty() {
            vec![None]
        } else {
            self.cal
                .calendars
                .iter()
                .filter(|c| !self.cal.hidden.contains(&c.id))
                .map(|c| Some(c.id.clone()))
                .collect()
        };
        // the other accounts too, unless only this one is asked
        let other_accounts: Vec<(String, session::SessionHandle)> =
            if !self.settings.general.combined_calendar {
                Vec::new()
            } else {
                self.others
                    .iter()
                    // only the signed in ones, the rest would only wait for a token
                    .filter(|o| matches!(o.session, outlook_core::SessionState::Ready { .. }))
                    // an imap account has no calendar: asking it only gave a warning
                    // line on the terminal every time the week was drawn
                    .filter(|o| !o.kind.is_mail_server())
                    // with groups: only the group the calendar is set to (or the switcher)
                    .filter(|o| self.in_calendar_group(&o.id))
                    .filter_map(|o| o.handle.clone().map(|h| (o.id.clone(), h)))
                    .collect()
            };
        if self.demo {
            // made-up events the first time, after that the list stays: the events
            // saved in the demo live only there
            if self.cal.all.is_empty() && self.cal.loaded.is_none() {
                self.cal.all = crate::demo::calendar_events(chrono::Utc::now().timestamp());
            }
            // "My calendars" and the split view were empty in the demo, its one calendar
            if self.cal.calendars.is_empty() {
                self.cal.calendars = crate::demo::calendars();
            }
            self.cal.loaded = Some((start, end));
            self.cal.error = None;
            self.cal.apply_filter();
            // a calendar switched off in My calendars: its events go from the grid too
            let hidden = self.cal.hidden.clone();
            self.cal.events.retain(|e| !hidden.contains(&e.calendar_id));
            return;
        }
        // the cached week right away; a forced reload (after a change) keeps what is on
        // screen, that is newer than the cache
        let cached = (!force || self.cal.all.is_empty()) && self.show_cached_range(start, end);
        if self.handle.is_none() && !self.dav_calendars().is_empty() {
            // only caldav calendars (an imap account): those are all there is
            self.cal.loaded = Some((start, end));
            self.cal.error = None;
            return;
        }
        // not marked as loaded: after the first sign-in it loads for real
        if self.no_account() && self.settings.dav.is_empty() {
            self.cal.error = Some(tr!("No account yet. Add one in Settings > Accounts to see your calendar").into());
            return;
        }
        // an imap or pop account: no calendar of its own, only caldav and the other
        // accounts. Without those it says where a calendar comes from
        let mail_server = self.kind_of(&self.active_id).is_mail_server();
        if mail_server && other_accounts.is_empty() {
            self.cal.loaded = Some((start, end));
            self.cal.error = self.dav_calendars().is_empty().then(|| {
                tr!("IMAP and POP accounts have no calendar. In Settings > Calendar & contact accounts: add one on this computer, or a CalDAV account").into()
            });
            return;
        }
        if self.handle.is_none() {
            self.cal.error = Some(if cached {
                tr!("Not signed in, this is the calendar of the last time").into()
            } else {
                tr!("Sign in to see the calendar").into()
            });
            return;
        }
        // not signed in (yet): its own calendar is skipped, a request would only wait
        // for a token; the other accounts still show
        let own_ready =
            matches!(self.session, outlook_core::SessionState::Ready { .. }) && !mail_server;
        self.cal.loading = true;
        self.cal.error = None;
        let generation = self.account_gen;
        self.server(
            tr!("Loading the calendar"),
            move |h| async move {
                // the other accounts at the same time, each with a limit: one account that
                // hangs (sign in not done) may not keep the week empty
                let others: Vec<_> = other_accounts
                    .into_iter()
                    .map(|(acct, h2)| {
                        tokio::spawn(async move {
                            let got = tokio::time::timeout(
                                OTHER_ACCOUNT_WAIT,
                                mail::calendar::calendar_view(&h2, start, end, None),
                            )
                            .await;
                            (acct, got)
                        })
                    })
                    .collect();
                let mut all = Vec::new();
                // the other accounts that gave nothing, they keep their cached events
                let mut missing: Vec<String> = Vec::new();
                let mut failed = (!own_ready).then(|| {
                    tr!("This account is not signed in, use Sign in in the status bar").to_owned()
                });
                let ids = if own_ready { ids } else { Vec::new() };
                for id in ids {
                    match mail::calendar::calendar_view(&h, start, end, id.as_deref()).await {
                        Ok(list) => all.extend(list.into_iter().map(|mut e| {
                            if let Some(id) = &id {
                                e.calendar_id = id.clone();
                            }
                            e
                        })),
                        // one calendar that fails (a shared one gone) does not hide the rest
                        Err(e) if id.is_some() => tracing::warn!("calendar not loaded: {e:#}"),
                        Err(e) => {
                            tracing::warn!("calendar: {e:#}");
                            failed = Some(format!("{e:#}").chars().take(200).collect::<String>());
                        }
                    }
                }
                for task in others {
                    match task.await {
                        Ok((acct, Ok(Ok(list)))) => all.extend(list.into_iter().map(|mut e| {
                            e.calendar_id = format!("acct:{acct}");
                            e
                        })),
                        Ok((acct, Ok(Err(e)))) => {
                            tracing::warn!("calendar of another account: {e:#}");
                            missing.push(acct);
                        }
                        Ok((acct, Err(_))) => {
                            tracing::warn!(
                                "calendar of account {acct} took too long, the cached one shows"
                            );
                            missing.push(acct);
                        }
                        Err(e) => tracing::warn!("calendar of another account crashed: {e}"),
                    }
                }
                all.sort_by_key(|e| e.start);
                Ok((all, failed, missing))
            },
            move |shell, (mut events, failed, missing), cx| {
                // an other account is open now: its page and its cache are not for these events
                if shell.account_gen != generation {
                    return;
                }
                // a newer range was asked in the mean time, this answer is old
                let (f, l) = shell.cal.days();
                if (local_midnight(f), local_midnight(l + Days::days(1))) != (start, end) {
                    return;
                }
                shell.cal.loading = false;
                if failed.is_none() {
                    shell.keep_cal_range(start, end, &mut events, &missing);
                    shell.cal.all = events;
                    shell.cal.apply_filter();
                    if let Some(t) = shell.cal.text.as_mut() {
                        t.mark_stale();
                    }
                } else if !cached {
                    // nothing cached to fall back on: what came, came
                    shell.cal.all = events;
                    shell.cal.apply_filter();
                }
                // a failed load is not "loaded": the next look asks again
                if failed.is_none() {
                    shell.cal.loaded = Some((start, end));
                }
                shell.cal.error = failed;
                cx.notify();
            },
            cx,
        );
    }

    pub fn toggle_calendar(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.cal.hidden.remove(&id) {
            self.cal.hidden.insert(id);
        }
        self.load_calendar(true, cx);
        cx.notify();
    }

    pub fn cal_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let d = self.cal.anchor();
        let n = match self.cal.mode {
            CalMode::Day => 1,
            CalMode::WorkWeek | CalMode::Week => 7,
            CalMode::Month => 0,
        };
        let next = if self.cal.mode == CalMode::Month {
            let first = d.with_day(1).unwrap_or(d);
            if forward {
                (first + Days::days(32)).with_day(1).unwrap_or(first)
            } else {
                (first - Days::days(1)).with_day(1).unwrap_or(first)
            }
        } else if forward {
            d + Days::days(n)
        } else {
            d - Days::days(n)
        };
        self.cal.anchor = Some(next);
        self.load_calendar(false, cx);
        cx.notify();
    }

    pub fn cal_today(&mut self, cx: &mut Context<Self>) {
        self.cal.anchor = None;
        self.cal.scrolled = false;
        self.load_calendar(false, cx);
        cx.notify();
    }

    pub fn cal_mode(&mut self, mode: CalMode, cx: &mut Context<Self>) {
        self.cal.mode = mode;
        if self.settings.general.calendar_view != mode.name() {
            self.update_settings(|s| s.general.calendar_view = mode.name().into(), cx);
        }
        // side by side is a day view, the week or month is one calendar again
        if mode != CalMode::Day {
            self.cal.split = false;
        }
        self.load_calendar(false, cx);
        cx.notify();
    }

    pub fn cal_goto(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.cal.anchor = Some(day);
        self.load_calendar(false, cx);
        cx.notify();
    }
}
