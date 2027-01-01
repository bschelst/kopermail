// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The mails of a mail merge: they wait in the Local outbox like any other, but go out one
//! by one on a clock of their own. A server sees a hundred mails in a second as spam, and
//! there has to be time to press Stop.

use lang::tr;
use super::*;

/// between two mails of a merge
const PACE: Duration = Duration::from_secs(3);
/// the time to press Stop before the first one goes, also with a shorter undo time
const FIRST: Duration = Duration::from_secs(10);
/// no account of the merge is online: look again after this
const OFFLINE: Duration = Duration::from_secs(30);
/// this many refused in a row is the server that has enough of it, not a wrong address
const REFUSED_IN_A_ROW: u32 = 3;
/// and then it waits this long
const LONG_BREAK: Duration = Duration::from_secs(60 * 60);

/// The clock of the mail merge, in the main window.
#[derive(Default)]
pub(crate) struct MergeRun {
    timer: Option<Task<()>>,
    /// nothing goes before this: the server was not there, or refused too many
    not_before: Option<Instant>,
    refused: u32,
    /// a new list does not go before this, the undo time
    first: Option<Instant>,
    /// this run has its card of a refused mail
    told: bool,
    /// the row of the mail that goes out now
    on_way: Option<(String, i64)>,
    /// that row when Stop was pressed meanwhile: it may never go again by itself
    stopped: Option<(String, i64)>,
}

impl MergeRun {
    fn undo_left(&self, now: Instant) -> Duration {
        self.first.map_or(Duration::ZERO, |t| t.saturating_duration_since(now))
    }

    /// Nothing goes before `until`. A longer break that runs already stays.
    fn pause(&mut self, until: Instant) {
        self.not_before = self.not_before.max(Some(until));
    }

    fn end_break(&mut self) {
        self.not_before = None;
        self.refused = 0;
        self.told = false;
    }

    /// One more is refused. Does it get a card? Not thirty for thirty wrong addresses: the
    /// first one, when it takes a break, and the last mail. Retry is only on a card.
    fn card(&mut self, left: usize) -> bool {
        self.refused += 1;
        !std::mem::replace(&mut self.told, true) || self.refused == REFUSED_IN_A_ROW || left == 0
    }
}

/// On a mail that was on its way at Stop, and did not come through.
pub(crate) const STOPPED: &str = lang::tk!("you stopped the mail merge while this mail was on its way. Look in Sent before you send it again");

fn waits(q: &Queued) -> bool {
    q.merge && q.refused.is_none()
}

/// The first waiting merge mail of a account that is online. One that may be out already goes
/// before the others: the look in Sent sees only the newest mails.
fn next_of(list: &[Queued], online: impl Fn(&str) -> bool) -> Option<usize> {
    let next = list.iter().position(|q| waits(q) && online(&q.account))?;
    // only of the same account, else it can hold up an other one
    let unsure = list.iter().position(|q| waits(q) && q.check && q.account == list[next].account);
    unsure.or(Some(next))
}

/// What the clock does now.
#[derive(Debug, PartialEq, Eq)]
enum Tick {
    Done,
    Wait(Duration),
    Send(usize),
}

/// `busy`: a mail is on its way. `pause`: what is left of the break the server asked.
fn next_step(list: &[Queued], busy: bool, pause: Option<Duration>, online: impl Fn(&str) -> bool) -> Tick {
    if !list.iter().any(waits) {
        // the last one can still break and come back
        return if busy { Tick::Wait(PACE) } else { Tick::Done };
    }
    if let Some(left) = pause.filter(|d| !d.is_zero()) {
        return Tick::Wait(left);
    }
    if busy {
        return Tick::Wait(PACE);
    }
    next_of(list, online).map_or(Tick::Wait(OFFLINE), Tick::Send)
}

/// `maybe` of the `n` broke halfway before, the server can have those.
fn stop_text(n: usize, maybe: usize) -> String {
    match maybe {
        _ if n == 0 => tr!("Mail merge stopped, the last mail was on its way already").to_owned(),
        0 => tr!("Mail merge stopped, {n} mail(s) did not go out", n = n),
        _ => tr!("Mail merge stopped, {n} mail(s) did not go out, {maybe} may have gone out", n = n - maybe, maybe = maybe),
    }
}

impl Shell {
    /// How many mails of a merge still have to go.
    pub(crate) fn merge_left(&self) -> usize {
        self.outbox.iter().filter(|q| waits(q)).count()
    }

    /// One is on its way now, Stop holds that one too when it breaks.
    pub(crate) fn merge_busy(&self) -> bool {
        self.merge_run.on_way.as_ref().is_some_and(|r| self.sending_rows.contains(r))
    }

    /// It waits longer because of the server, for the status bar.
    pub(crate) fn merge_paused(&self) -> bool {
        self.merge_run.not_before.is_some_and(|t| t > Instant::now())
    }

    /// One mail for each person, all of them in the Local outbox or none.
    pub(crate) fn queue_merge(
        &mut self,
        account: &str,
        drafts: Vec<Draft>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.demo {
            return Err(tr!("Demo mode: nothing was sent").into());
        }
        let mut list: Vec<Queued> = drafts
            .into_iter()
            .map(|d| Queued { merge: true, ..fresh(account.to_owned(), ComposeKind::New, d, None) })
            .collect();
        let ids = self.save_all(account, &list).map_err(|e| {
            tracing::warn!("mail merge: not saved in the outbox: {e:#}");
            tr!("The mails could not be saved in the Local outbox, nothing was sent").to_owned()
        })?;
        for (q, id) in list.iter_mut().zip(ids) {
            q.row = Some(id);
        }
        tracing::info!("mail merge: {} mail(s) of {account} in the outbox", list.len());
        self.outbox.append(&mut list);
        let undo = Duration::from_secs(u64::from(self.settings.mail.undo_send_secs));
        // a break the server asked for stays, also for a new list
        if !self.merge_paused() {
            self.merge_run.refused = 0;
        }
        self.merge_run.told = false;
        let first = undo.max(FIRST);
        self.merge_run.first = Some(Instant::now() + first);
        self.start_merge(first, cx);
        cx.notify();
        Ok(())
    }

    fn save_all(&self, account: &str, list: &[Queued]) -> anyhow::Result<Vec<i64>> {
        let store = self.store_for(account).ok_or_else(|| anyhow::anyhow!("no cache for account {account}"))?;
        let rows = list.iter().map(super::rows::encode).collect::<anyhow::Result<Vec<_>>>()?;
        let mut s = store.lock().map_err(|_| anyhow::anyhow!("the cache is locked"))?;
        Ok(s.outbox_add_all(account, &rows)?)
    }

    /// The clock from the start, `first` before the next mail. Nothing when none waits.
    pub(super) fn start_merge(&mut self, first: Duration, cx: &mut Context<Self>) {
        if self.merge_left() == 0 {
            return;
        }
        self.merge_run.timer = Some(cx.spawn(async move |this, cx| {
            let mut wait = first;
            loop {
                cx.background_executor().timer(wait).await;
                match this.update(cx, |shell, cx| shell.merge_tick(cx)) {
                    Ok(Some(next)) => wait = next,
                    _ => return,
                }
            }
        }));
    }

    /// After a start of the app, or when the last one broke: what is left goes on.
    pub(super) fn resume_merge(&mut self, cx: &mut Context<Self>) {
        if self.merge_run.timer.is_none() {
            self.start_merge(FIRST, cx);
        }
    }

    /// Retry on refused ones: they go one by one again, without the break.
    pub(crate) fn merge_again(&mut self, cx: &mut Context<Self>) {
        if self.merge_left() > 0 {
            // only the break: a mail on its way stays known, else Stop does not hold it
            self.merge_run.end_break();
            self.start_merge(self.merge_run.undo_left(Instant::now()).max(PACE), cx);
        }
    }

    /// Send the next one. Gives how long to wait then, None when there are no more.
    fn merge_tick(&mut self, cx: &mut Context<Self>) -> Option<Duration> {
        let step = next_step(
            &self.outbox,
            !self.sending_rows.is_empty(),
            self.merge_run.not_before.map(|t| t.saturating_duration_since(Instant::now())),
            |a| self.ready_handle(a).is_some(),
        );
        match step {
            Tick::Done => {
                self.merge_run.timer = None;
                None
            }
            Tick::Wait(d) => Some(d),
            Tick::Send(i) => {
                self.merge_run.not_before = None;
                let q = self.outbox.remove(i);
                self.merge_run.on_way = q.row.map(|r| (q.account.clone(), r));
                self.send_now(q, cx);
                cx.notify();
                Some(PACE)
            }
        }
    }

    /// Send now on one of them: it does not wait for its turn, for the rest it stays a merge
    /// mail (Stop, and never twice). Is an other one on its way, then it is the next.
    pub(crate) fn merge_now(&mut self, i: usize, cx: &mut Context<Self>) {
        let q = self.outbox.remove(i);
        if self.ready_handle(&q.account).is_none() || !self.sending_rows.is_empty() {
            self.outbox.insert(0, q);
            self.notice = Some(tr!("This mail goes as soon as the mail merge can").into());
        } else {
            self.merge_run.on_way = q.row.map(|r| (q.account.clone(), r));
            self.send_now(q, cx);
        }
        cx.notify();
    }

    /// One went out. The notice comes with the last one, not a hundred times.
    pub(super) fn merge_sent(&mut self, account: &str, row: Option<i64>, late: &str, cx: &mut Context<Self>) {
        self.merge_run.refused = 0;
        // the last one before Stop came through: the notice of Stop stays
        if self.merge_was_stopped(account, row) {
            self.refresh_sent_items(account, cx);
            return;
        }
        if self.merge_left() > 0 {
            return;
        }
        // Retry for the ones refused on the way, their card is gone by now
        let again = self.outbox.iter().find(|q| {
            q.merge && q.account == account && q.refused.is_some() && crate::outbox_notice::retry_goes(q)
        });
        if let Some(why) = again.and_then(|q| q.refused.clone()) {
            self.bell_refused(account, &why, cx);
        }
        let not_sent = self.outbox.iter().filter(|q| q.merge && q.refused.is_some()).count();
        self.notice = Some(match not_sent {
            0 => tr!("Mail merge done, every mail is sent{late}", late = late),
            n => tr!("Mail merge done, {n} mail(s) not sent: see the Local outbox{late}", n = n, late = late),
        });
        self.refresh_sent_items(account, cx);
    }

    /// Was this mail on its way when Stop was pressed? Says it once.
    fn merge_was_stopped(&mut self, account: &str, row: Option<i64>) -> bool {
        self.merge_run.stopped.take_if(|(a, r)| a == account && Some(*r) == row).is_some()
    }

    /// A merge mail that broke after Stop waits for the user, it does not go again.
    pub(super) fn merge_stopped_why(&mut self, q: &Queued) -> Option<String> {
        (q.merge && self.merge_was_stopped(&q.account, q.row)).then(|| STOPPED.to_owned())
    }

    /// The same on disk, for when the app closes before the answer of the server is there.
    /// False: that did not work.
    fn stop_on_way(&mut self) -> bool {
        let Some((account, row)) = self.merge_run.on_way.take().filter(|r| self.sending_rows.contains(r)) else {
            return true;
        };
        let saved = self.refuse_row(&account, row);
        if let Err(e) = &saved {
            tracing::warn!("mail merge: the mail on its way is not marked as stopped: {e:#}");
        }
        self.merge_run.stopped = Some((account, row));
        saved.is_ok()
    }

    fn refuse_row(&self, account: &str, row: i64) -> anyhow::Result<()> {
        let store = self.store_for(account).ok_or_else(|| anyhow::anyhow!("no cache for account {account}"))?;
        let mut s = store.lock().map_err(|_| anyhow::anyhow!("the cache is locked"))?;
        // gone already: it was sent
        let Some((_, data)) = s.outbox(account)?.into_iter().find(|(id, _)| *id == row) else { return Ok(()) };
        s.outbox_update(row, &super::rows::refused_row(&data, STOPPED)?)?;
        Ok(())
    }

    /// The server was not there: the others would break too and lose their tries.
    pub(super) fn merge_broke(&mut self) {
        self.merge_run.pause(Instant::now() + RETRY_EVERY);
    }

    /// One was refused. A few in a row: the limit of the server, so it takes a break.
    /// Gives if this one gets a card.
    pub(super) fn merge_refused(&mut self) -> bool {
        let left = self.merge_left();
        let card = self.merge_run.card(left);
        if self.merge_run.refused >= REFUSED_IN_A_ROW && left > 0 {
            tracing::warn!("mail merge: {} refused in a row, it waits an hour", self.merge_run.refused);
            self.merge_run.pause(Instant::now() + LONG_BREAK);
        }
        card
    }

    /// Stop in the status bar: what did not go yet is out of the Local outbox.
    pub(crate) fn stop_merge(&mut self, cx: &mut Context<Self>) {
        let (gone, rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.outbox).into_iter().partition(waits);
        self.outbox = rest;
        let mut kept = !self.stop_on_way();
        self.merge_run = MergeRun { stopped: self.merge_run.stopped.take(), ..MergeRun::default() };
        let mut accounts: Vec<&str> = gone.iter().map(|q| q.account.as_str()).collect();
        accounts.sort_unstable();
        accounts.dedup();
        for a in accounts {
            let ids: Vec<i64> = gone.iter().filter(|q| q.account == a).filter_map(|q| q.row).collect();
            if let Err(e) = self.forget_rows(a, &ids) {
                tracing::warn!("mail merge: stopped, but its rows are still there: {e:#}");
                kept = true;
            }
        }
        self.notice = Some(if kept {
            tr!("Mail merge stopped, but the outbox on disk could not be changed: mails can go on at the next start of Kopermail").into()
        } else {
            stop_text(gone.len(), gone.iter().filter(|q| q.check).count())
        });
        cx.notify();
    }

    fn forget_rows(&self, account: &str, ids: &[i64]) -> anyhow::Result<()> {
        // no cache: the account is gone and its rows with it
        let Some(store) = self.store_for(account) else { return Ok(()) };
        let mut s = store.lock().map_err(|_| anyhow::anyhow!("the cache is locked"))?;
        Ok(s.outbox_remove_all(ids)?)
    }

    /// --demo-open=merge-run: some mails of a merge that wait.
    pub(crate) fn demo_merge_run(&mut self) {
        for who in ["ann", "bob", "carla"] {
            let draft = Draft {
                to: vec![format!("{who}@example.com")],
                subject: "Invitation for the open day".into(),
                ..Draft::default()
            };
            let q = fresh(self.active_id.clone(), ComposeKind::New, draft, None);
            self.outbox.push(Queued { merge: true, ..q });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(account: &str, merge: bool, refused: bool) -> Queued {
        Queued {
            merge,
            refused: refused.then(|| "no".into()),
            ..fresh(account.into(), ComposeKind::New, Draft::default(), None)
        }
    }

    #[test]
    fn only_waiting_merge_mails_of_a_account_online() {
        let list = [q("a", false, false), q("a", true, true), q("b", true, false), q("a", true, false)];
        assert_eq!(next_of(&list, |_| true), Some(2));
        assert_eq!(next_of(&list, |a| a == "a"), Some(3));
        assert_eq!(next_of(&list, |_| false), None);
        assert_eq!(next_of(&list[..2], |_| true), None);
        // parked behind the others after a lost answer
        let unsure = Queued { check: true, ..q("a", true, false) };
        let list = [q("a", true, false), q("a", true, false), unsure];
        assert_eq!(next_of(&list, |_| true), Some(2));
        assert_eq!(next_of(&list[..2], |_| true), Some(0));
        let other = Queued { check: true, ..q("b", true, false) };
        assert_eq!(next_of(&[q("a", true, false), other], |_| true), Some(0));
    }

    #[test]
    fn one_by_one_and_never_during_a_break() {
        let list = [q("a", false, false), q("a", true, false), q("a", true, false)];
        let on = |_: &str| true;
        assert_eq!(next_step(&list, false, None, on), Tick::Send(1));
        assert_eq!(next_step(&list, true, None, on), Tick::Wait(PACE));
        let min = Duration::from_secs(60);
        assert_eq!(next_step(&list, false, Some(min), on), Tick::Wait(min));
        assert_eq!(next_step(&list, false, Some(Duration::ZERO), on), Tick::Send(1));
        assert_eq!(next_step(&list, false, None, |_| false), Tick::Wait(OFFLINE));
        // the last one is on its way, it can come back
        assert_eq!(next_step(&list[..1], true, None, on), Tick::Wait(PACE));
        assert_eq!(next_step(&list[..1], false, None, on), Tick::Done);
        // refused ones wait for the user, not for the clock
        assert_eq!(next_step(&[q("a", true, true)], false, None, on), Tick::Done);
    }

    #[test]
    fn a_stopped_mail_waits_for_the_user_and_keeps_its_mark() {
        let sent = q("a", true, false);
        let mark = sent.draft.outbox_id.clone();
        let row = super::super::rows::encode(&sent).unwrap();
        let back = super::super::rows::decode(&super::super::rows::refused_row(&row, STOPPED).unwrap()).unwrap();
        assert_eq!(back.refused.as_deref(), Some(STOPPED));
        assert!(back.merge && mark.is_some());
        assert_eq!(back.draft.maybe_sent, mark);
    }

    #[test]
    fn retry_only_ends_the_break() {
        let row = Some(("a".to_owned(), 1));
        let now = Instant::now();
        let mut run = MergeRun {
            first: Some(now + LONG_BREAK),
            not_before: Some(Instant::now() + LONG_BREAK),
            refused: 3,
            on_way: row.clone(),
            stopped: row.clone(),
            ..MergeRun::default()
        };
        run.end_break();
        assert!(run.not_before.is_none() && run.refused == 0);
        // the undo time of a new list stays
        assert_eq!(run.undo_left(now), LONG_BREAK);
        assert_eq!(run.undo_left(now + LONG_BREAK), Duration::ZERO);
        assert_eq!((run.on_way, run.stopped), (row.clone(), row));
    }

    #[test]
    fn a_short_pause_does_not_end_a_long_one() {
        let now = Instant::now();
        let mut run = MergeRun::default();
        run.pause(now + RETRY_EVERY);
        run.pause(now + LONG_BREAK);
        run.pause(now + RETRY_EVERY);
        assert_eq!(run.not_before, Some(now + LONG_BREAK));
    }

    #[test]
    fn a_few_cards_for_many_refused() {
        let mut run = MergeRun::default();
        let got: Vec<bool> = (0..5).rev().map(|left| run.card(left)).collect();
        assert_eq!(got, [true, false, true, false, true]);
        run.end_break();
        assert!(run.card(4));
    }

    #[test]
    fn stop_tells_what_may_be_out() {
        assert!(stop_text(0, 0).contains("on its way already"));
        assert_eq!(stop_text(3, 0), "Mail merge stopped, 3 mail(s) did not go out");
        assert_eq!(stop_text(3, 1), "Mail merge stopped, 2 mail(s) did not go out, 1 may have gone out");
    }

    #[test]
    fn a_restart_knows_it_is_a_merge() {
        let row = super::super::rows::encode(&q("a", true, false)).unwrap();
        assert!(super::super::rows::decode(&row).unwrap().merge);
        // a row of a version before: a normal mail
        let mut old: serde_json::Value = serde_json::from_slice(&row).unwrap();
        old.as_object_mut().unwrap().remove("merge");
        let old = serde_json::to_vec(&old).unwrap();
        assert!(!super::super::rows::decode(&old).unwrap().merge);
    }
}
