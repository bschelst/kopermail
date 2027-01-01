// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Changes to dav events: save from the form, move by dragging, remove one or the
//! whole series. Every write carries If-Match (or If-None-Match for a new one); when the
//! server copy changed in the mean time we fetch it again and tell the user.

use lang::tr;
use dav::client::Cond;
use dav::ical_write::{EventDraft, add_exdate, add_wall, master_times, new_event, update_event, wall_between};
use gpui::Context;
use mail::calendar::{NewEvent, Scope, ShowAs};
use mail::recurrence::{Recurrence, Repeat};

use super::cal::{local_tz, parse_event_id};
use super::{ItemRef, now};
use crate::state::Shell;

pub(crate) enum Write {
    Put { body: String, cond: Cond },
    Delete { etag: Option<String> },
}

const ICS: &str = "text/calendar; charset=utf-8";

/// The RRULE of a series the form made.
fn rrule_of(r: &Recurrence, all_day: bool) -> String {
    let base = match r.repeat {
        Repeat::Never | Repeat::Daily => "FREQ=DAILY",
        Repeat::Workdays => "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
        Repeat::Weekly => "FREQ=WEEKLY",
        Repeat::Monthly => "FREQ=MONTHLY",
        Repeat::Yearly => "FREQ=YEARLY",
    };
    match r.until {
        // all day: UNTIL is a date; else the end of that day in utc, so it is in
        Some(d) if all_day => format!("{base};UNTIL={}", d.format("%Y%m%d")),
        Some(d) => format!("{base};UNTIL={}T235959Z", d.format("%Y%m%d")),
        None => base.to_owned(),
    }
}

fn tz_name() -> Option<String> {
    iana_time_zone::get_timezone().ok().filter(|z| z.parse::<chrono_tz::Tz>().is_ok())
}

/// The draft of the dav writer from the form.
fn draft_of(ev: &NewEvent, uid: String, old_description: String, organizer: &str) -> EventDraft {
    let attendees: Vec<String> = ev
        .attendees
        .iter()
        .filter_map(|a| mail::bare_address(a).map(|x| x.to_string()))
        .collect();
    EventDraft {
        uid,
        summary: ev.subject.clone(),
        location: ev.location.clone(),
        description: if ev.keep_body {
            old_description
        } else if ev.body_html.trim().is_empty() {
            String::new()
        } else {
            mail::format::html_to_text(&ev.body_html).trim().to_owned()
        },
        start: ev.start,
        end: ev.end,
        all_day: ev.all_day,
        tz: tz_name(),
        rrule: ev.recurrence.as_ref().map(|r| rrule_of(r, ev.all_day)),
        organizer: (!attendees.is_empty() && organizer.contains('@')).then(|| organizer.to_owned()),
        attendees,
        set_people: true,
        transparent: ev.show_as == ShowAs::Free,
    }
}

impl Shell {
    /// Save the form into a dav calendar: a change of `editing`, or new in `cal_id`.
    pub(crate) fn dav_save_event(&mut self, ev: NewEvent, editing: Option<String>, cal_id: String, cx: &mut Context<Self>) {
        let done = match editing {
            Some(id) => self.dav_change_event(&ev, &id),
            None => self.dav_new_event(&ev, &cal_id),
        };
        match done {
            Ok((r, w, note)) => {
                if let Some(f) = self.cal.form.as_mut() {
                    f.busy = true;
                    f.error = None;
                }
                self.dav_write(r, w, note, cx);
            }
            Err(msg) => {
                if let Some(f) = self.cal.form.as_mut() {
                    f.error = Some(msg.clone());
                }
                self.notice = Some(msg);
            }
        }
        cx.notify();
    }

    fn dav_new_event(&self, ev: &NewEvent, cal_id: &str) -> Result<(ItemRef, Write, &'static str), String> {
        let (acct, coll) = self.dav_coll(cal_id).ok_or(tr!("That calendar is gone"))?;
        if !coll.can_write {
            return Err(tr!("That calendar is read only").into());
        }
        let uid = uuid::Uuid::new_v4().to_string();
        let draft = draft_of(ev, uid.clone(), String::new(), &acct.email);
        let r = ItemRef {
            acct: acct.id.clone(),
            coll: coll.url.clone(),
            href: format!("{}{uid}.ics", coll.url),
        };
        let body = new_event(&draft, now());
        Ok((r, Write::Put { body, cond: Cond::New }, tr!("Saved in your calendar")))
    }

    fn dav_change_event(&self, ev: &NewEvent, id: &str) -> Result<(ItemRef, Write, &'static str), String> {
        let (r, item) = self.dav_item_of(id).ok_or(tr!("That event is not here any more, refresh the calendar"))?;
        self.dav_writable(&r)?;
        let master = dav::ical::master(&item.data).ok_or(tr!("The event on the server can not be read"))?;
        let email = self.dav_account(&r.acct).map(|a| a.email.clone()).unwrap_or_default();
        let draft = draft_of(ev, master.uid.clone(), master.description.clone(), &email);
        // a series: the form shows one of it, the master moves as much as that one did
        let shift = match (master.recurring, parse_event_id(id).and_then(|(_, s)| s)) {
            (true, Some(occ_start)) => master_times(&item.data, local_tz()).map(|(ms, _)| {
                // all day times are utc midnights, no summer time in those
                let tz = if ev.all_day { chrono_tz::UTC } else { local_tz() };
                let s = add_wall(ms, wall_between(occ_start, ev.start, &tz), &tz);
                (s, s + (ev.end - ev.start))
            }),
            _ => None,
        };
        let body = update_event(&item.data, &draft, shift, now()).ok_or(tr!("The event on the server can not be read"))?;
        let note = if master.recurring { tr!("Changed, the whole series") } else { tr!("Changed") };
        Ok((r, Write::Put { body, cond: cond_of(&item.etag) }, note))
    }

    fn dav_writable(&self, r: &ItemRef) -> Result<(), String> {
        let ok = self
            .dav_account(&r.acct)
            .and_then(|a| a.collections.iter().find(|c| c.url == r.coll))
            .is_some_and(|c| c.can_write);
        if ok { Ok(()) } else { Err(tr!("That calendar is read only").into()) }
    }

    /// An event dragged to another time.
    pub(crate) fn dav_move_event(&mut self, id: String, start: i64, end: i64, cx: &mut Context<Self>) {
        let made = (|| {
            let (r, item) = self.dav_item_of(&id).ok_or(tr!("That event is not here any more"))?;
            self.dav_writable(&r)?;
            let m = dav::ical::master(&item.data).ok_or(tr!("The event can not be read"))?;
            if m.recurring {
                return Err(tr!("A repeating event moves in the form (Edit), it moves the whole series").to_owned());
            }
            let draft = EventDraft {
                uid: m.uid,
                summary: m.summary,
                location: m.location,
                description: m.description,
                start,
                end,
                all_day: m.all_day,
                tz: tz_name(),
                transparent: m.transparent,
                ..EventDraft::default()
            };
            let body = update_event(&item.data, &draft, None, now()).ok_or(tr!("The event can not be read"))?;
            Ok((r, Write::Put { body, cond: cond_of(&item.etag) }))
        })();
        match made {
            Ok((r, w)) => self.dav_write(r, w, tr!("Moved"), cx),
            Err(e) => self.notice = Some(e),
        }
        cx.notify();
    }

    /// A repeating event dragged: the whole series moves `delta` seconds on the clock,
    /// trough its master.
    pub(crate) fn dav_move_series(&mut self, id: String, delta: i64, cx: &mut Context<Self>) {
        let made = (|| {
            let (r, item) = self.dav_item_of(&id).ok_or(tr!("That event is not here any more"))?;
            self.dav_writable(&r)?;
            let m = dav::ical::master(&item.data).ok_or(tr!("The event can not be read"))?;
            let (ms, me) = master_times(&item.data, local_tz()).ok_or(tr!("The event can not be read"))?;
            let start = add_wall(ms, delta, &local_tz());
            let end = start + (me - ms);
            let draft = EventDraft {
                uid: m.uid,
                summary: m.summary,
                location: m.location,
                description: m.description,
                start,
                end,
                all_day: m.all_day,
                tz: tz_name(),
                transparent: m.transparent,
                ..EventDraft::default()
            };
            let body = update_event(&item.data, &draft, Some((start, end)), now())
                .ok_or(tr!("The event can not be read"))?;
            Ok::<_, String>((r, Write::Put { body, cond: cond_of(&item.etag) }))
        })();
        match made {
            Ok((r, w)) => self.dav_write(r, w, tr!("Moved the series"), cx),
            Err(e) => self.notice = Some(e),
        }
        cx.notify();
    }

    /// Remove an event: this one of a series (EXDATE) or all of it.
    pub(crate) fn dav_remove_event(&mut self, id: String, scope: Scope, cx: &mut Context<Self>) {
        let made = (|| {
            let (r, item) = self.dav_item_of(&id).ok_or(tr!("That event is not here any more"))?;
            self.dav_writable(&r)?;
            let one_of_series = scope == Scope::This && dav::ical::master(&item.data).is_some_and(|m| m.recurring);
            match (one_of_series, parse_event_id(&id).and_then(|(_, s)| s)) {
                (true, Some(start)) => {
                    let all_day = dav::ical::master(&item.data).is_some_and(|m| m.all_day);
                    let body = add_exdate(&item.data, start, all_day).ok_or(tr!("The event can not be read"))?;
                    Ok::<_, String>((r, Write::Put { body, cond: cond_of(&item.etag) }, tr!("Removed this one")))
                }
                _ => Ok((
                    r,
                    Write::Delete { etag: Some(item.etag.clone()).filter(|e| !e.is_empty()) },
                    tr!("Removed"),
                )),
            }
        })();
        match made {
            Ok((r, w, note)) => self.dav_write(r, w, note, cx),
            Err(e) => self.notice = Some(e),
        }
        cx.notify();
    }

    /// Do the write; then sync that collection. A conflict: the newest copy comes and
    /// the user hears why the change did not go.
    pub(crate) fn dav_write(&mut self, r: ItemRef, w: Write, note: &'static str, cx: &mut Context<Self>) {
        if self.demo {
            self.dav_write_demo(&r, w);
            self.cal.form = None;
            self.people.form = None;
            self.notice = Some(tr!("{what} (demo, only on this screen)", what = note));
            self.dav_refresh_views(cx);
            return;
        }
        if self.dav_account(&r.acct).is_some_and(|a| a.local) {
            self.dav_write_local(&r, w, note, cx);
            return;
        }
        let Some(login) = self.dav_account(&r.acct).and_then(|a| self.dav_login(a)) else {
            self.notice = Some(tr!("No password for that calendar in the keyring").into());
            return;
        };
        let target = r.clone();
        let task = self.rt.spawn(async move {
            let client = dav::DavClient::new(login)?;
            let url = url::Url::parse(&target.href).map_err(|e| dav::DavError::BadUrl(e.to_string()))?;
            match w {
                Write::Put { body, cond } => client.put(&url, if target.href.ends_with(".vcf") { "text/vcard; charset=utf-8" } else { ICS }, body, &cond).await.map(|_| ()),
                Write::Delete { etag } => client.delete(&url, etag.as_deref()).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                let failed = match outcome {
                    Ok(Ok(())) => None,
                    Ok(Err(dav::DavError::Conflict)) => Some(
                        tr!("It was changed on the server in the mean time. The newest version shows now, \
                         make your change again if it is still needed.")
                            .to_owned(),
                    ),
                    Ok(Err(e)) => Some(tr!("Saving failed: {e}", e = e)),
                    Err(e) => Some(tr!("Saving crashed: {e}", e = e)),
                };
                match &failed {
                    None => {
                        shell.cal.form = None;
                        shell.people.form = None;
                        shell.notice = Some(note.into());
                    }
                    Some(msg) => {
                        if let Some(f) = shell.cal.form.as_mut() {
                            f.busy = false;
                            f.error = Some(msg.clone());
                        }
                        if let Some(f) = shell.people.form.as_mut() {
                            f.error = Some(msg.clone());
                        }
                        shell.notice = Some(msg.clone());
                    }
                }
                // the server copy in both cases: after a save its new etag, after a
                // conflict the version of the other device
                shell.dav_sync_some(&r.acct, Some(r.coll.clone()), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// "On this computer": the copy is the only place, the write goes in it and is kept
    /// in the encrypted store at once. A failed save says so, the change is then only on
    /// the screen until the app closes.
    fn dav_write_local(&mut self, r: &ItemRef, w: Write, note: &'static str, cx: &mut Context<Self>) {
        // the item is new or changed: an etag of the time, there is no server to give one
        let st = self.dav.colls.entry(r.coll.clone()).or_default();
        match w {
            Write::Put { body, .. } => {
                st.items.insert(r.href.clone(), dav::Item { etag: format!("\"local-{}\"", now()), data: body });
            }
            Write::Delete { .. } => {
                st.items.remove(&r.href);
            }
        }
        let kept = match (self.dav_store(), self.dav.colls.get(&r.coll)) {
            (Some(store), Some(st)) => match store.lock() {
                Ok(mut s) => super::cache::save(&mut s, &r.coll, st, now()),
                Err(_) => Err(tr!("the store is locked").to_owned()),
            },
            _ => Err(tr!("the local store could not be opened").to_owned()),
        };
        match kept {
            Ok(()) => {
                self.cal.form = None;
                self.people.form = None;
                self.notice = Some(note.into());
            }
            Err(e) => {
                tracing::warn!("dav: local save failed: {e}");
                let msg = tr!("Saving on this computer failed: {e}", e = e);
                if let Some(f) = self.cal.form.as_mut() {
                    f.busy = false;
                    f.error = Some(msg.clone());
                }
                if let Some(f) = self.people.form.as_mut() {
                    f.error = Some(msg.clone());
                }
                self.notice = Some(msg);
            }
        }
        self.dav_refresh_views(cx);
        cx.notify();
    }

    /// The demo has no server: the write goes straight into the copy.
    fn dav_write_demo(&mut self, r: &ItemRef, w: Write) {
        let st = self.dav.colls.entry(r.coll.clone()).or_default();
        match w {
            Write::Put { body, .. } => {
                st.items.insert(r.href.clone(), dav::Item { etag: format!("\"demo-{}\"", now()), data: body });
            }
            Write::Delete { .. } => {
                st.items.remove(&r.href);
            }
        }
    }
}

fn cond_of(etag: &str) -> Cond {
    if etag.is_empty() {
        // no etag from the server: we can not guard it, a plain overwrite
        Cond::Match("*".into())
    } else {
        Cond::Match(etag.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_rules_from_the_form() {
        let r = Recurrence {
            repeat: Repeat::Workdays,
            until: chrono::NaiveDate::from_ymd_opt(2026, 8, 1),
            local_start: chrono::NaiveDateTime::default(),
            local_end: chrono::NaiveDateTime::default(),
            time_zone: "UTC".into(),
        };
        assert_eq!(rrule_of(&r, false), "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;UNTIL=20260801T235959Z");
        assert_eq!(rrule_of(&Recurrence { until: None, repeat: Repeat::Monthly, ..r.clone() }, true), "FREQ=MONTHLY");
        assert_eq!(rrule_of(&r, true), "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;UNTIL=20260801");
    }

    #[test]
    fn the_form_becomes_a_draft() {
        let ev = NewEvent {
            subject: "Talk".into(),
            body_html: "<p>Hello <b>there</b></p>".into(),
            attendees: vec!["Ann <ann@x.org>".into(), "bad".into()],
            show_as: ShowAs::Free,
            ..NewEvent::default()
        };
        let d = draft_of(&ev, "u".into(), "old".into(), "me@x.org");
        assert!(d.description.contains("Hello"));
        assert_eq!(d.attendees, vec!["ann@x.org"]);
        assert_eq!(d.organizer.as_deref(), Some("me@x.org"));
        assert!(d.transparent);
        let keep = NewEvent { keep_body: true, ..ev };
        assert_eq!(draft_of(&keep, "u".into(), "old".into(), "").description, "old");
    }
}
