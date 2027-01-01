// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Remind me if no reply": after a sent mail with `remind_at`, a reminder is kept in
//! the encrypted cache of its account (kv, so it survives a restart). The minute tick
//! looks at the ones that are due: nobody answered in that conversation, then it goes
//! in the bell as "No reply yet". A reply came, then it goes away without a word.
//! Only what the cache knows is used, the server is not asked.

use lang::tr;
use serde::{Deserialize, Serialize};

use mail::{ComposeKind, Draft};
use outlook_core::MessageSummary;

use crate::bell::{BellItem, BellTarget};
use crate::state::Shell;

const KV_KEY: &str = "reply_reminders:v1";
/// reminders per account, the ones due last go first when there are more
pub(crate) const MAX_REMINDERS: usize = 200;
const MAX_SUBJECT: usize = 300;
const MAX_TO: usize = 50;
const DAY: i64 = 24 * 3600;
/// the sent mail in the cache is this close to the send time (a scheduled send of
/// exchange, a slow smtp or sync)
const SENT_EARLY: i64 = 10 * 60;
const SENT_LATE: i64 = 6 * 3600;
/// mails of the subject search, newest first; enough for a busy thread
const SEARCH_LIMIT: u32 = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Reminder {
    pub subject: String,
    /// bare addresses in lower case of To, Cc and Bcc
    pub to: Vec<String>,
    /// when it went (or goes, a mail for later), unix seconds
    pub sent_at: i64,
    pub due: i64,
    /// the conversation of the answered mail, empty for a new mail or a forward
    #[serde(default)]
    pub conversation: String,
    /// the answered mail, opened when the sent one is not in the cache
    #[serde(default)]
    pub original: Option<String>,
}

/// The subject without RE:/FW: in front, the case as it was.
pub(crate) fn strip_prefixes(s: &str) -> &str {
    let mut t = s.trim();
    loop {
        // ascii lower case keeps the byte length, so the cut fits on t too
        let lower = t.to_ascii_lowercase();
        let cut = ["re:", "fw:", "fwd:", "aw:", "wg:", "sv:", "antw:"]
            .iter()
            .find(|p| lower.starts_with(*p))
            .map(|p| p.len());
        match cut {
            Some(n) => t = t.get(n..).unwrap_or("").trim_start(),
            None => break,
        }
    }
    t.trim_end()
}

/// The subject without RE:/FW: in front, lower case: what a reply keeps of it.
pub(crate) fn core_subject(s: &str) -> String {
    strip_prefixes(s).to_lowercase()
}

/// A reminder for a mail that goes now, None when it has none (or a time that makes
/// no sense). A reminder before the send time of a mail for later counts from then.
pub(crate) fn reminder_for(
    kind: &ComposeKind,
    draft: &Draft,
    conversation: &str,
    now: i64,
) -> Option<Reminder> {
    let at = draft.remind_at?;
    let sent_at = draft.send_at.filter(|&t| t > now).unwrap_or(now);
    if at - sent_at > crate::compose::MAX_REMIND_AHEAD {
        return None;
    }
    let due = if at > sent_at { at } else { sent_at + DAY };
    let to: Vec<String> = draft
        .to
        .iter()
        .chain(&draft.cc)
        .chain(&draft.bcc)
        .filter_map(|r| mail::bare_address(r).map(str::to_ascii_lowercase))
        .take(MAX_TO)
        .collect();
    let (conversation, original) = match kind {
        ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) => {
            (conversation.to_owned(), Some(id.clone()))
        }
        // a forward goes to other people, the old thread answering is no reply on it
        ComposeKind::Forward(id) => (String::new(), Some(id.clone())),
        ComposeKind::New => (String::new(), None),
    };
    Some(Reminder {
        subject: draft.subject.chars().take(MAX_SUBJECT).collect(),
        to,
        sent_at,
        due,
        conversation,
        original,
    })
}

/// The list with one more, bounded: the ones due last go when it is full. The same
/// mail twice (a retry, the queue written two times) keeps only the newest.
pub(crate) fn with_reminder(list: &[Reminder], r: Reminder) -> Vec<Reminder> {
    let mut out: Vec<Reminder> = list
        .iter()
        .filter(|o| !(o.subject == r.subject && o.sent_at == r.sent_at && o.to == r.to))
        .cloned()
        .collect();
    out.push(r);
    out.sort_by_key(|r| r.due);
    out.truncate(MAX_REMINDERS);
    out
}

/// (due now, still waiting)
pub(crate) fn split_due(list: Vec<Reminder>, now: i64) -> (Vec<Reminder>, Vec<Reminder>) {
    list.into_iter().partition(|r| r.due <= now)
}

fn is_mine(addr: &str, mine: &[String]) -> bool {
    let a = addr.trim().to_ascii_lowercase();
    mine.iter().any(|m| m.eq_ignore_ascii_case(&a))
}

/// The sent mail itself in the cache: from me, same subject, near the send time.
pub(crate) fn find_sent<'a>(
    r: &Reminder,
    mails: &'a [MessageSummary],
    mine: &[String],
) -> Option<&'a MessageSummary> {
    let core = core_subject(&r.subject);
    mails
        .iter()
        .filter(|m| !m.is_draft && is_mine(&m.from_address, mine))
        .filter(|m| core_subject(&m.subject) == core)
        .filter(|m| m.received >= r.sent_at - SENT_EARLY && m.received <= r.sent_at + SENT_LATE)
        .min_by_key(|m| (m.received - r.sent_at).abs())
}

/// Somebody else wrote in the conversation after the send: in the same conversation,
/// or (no conversation known) the same subject from one of the people it went to.
pub(crate) fn has_reply(
    r: &Reminder,
    sent: Option<&MessageSummary>,
    mails: &[MessageSummary],
    mine: &[String],
) -> bool {
    let core = core_subject(&r.subject);
    let convs: Vec<&str> = [
        r.conversation.as_str(),
        sent.map_or("", |m| m.conversation_id.as_str()),
    ]
    .into_iter()
    .filter(|c| !c.is_empty())
    .collect();
    mails.iter().any(|m| {
        let from = m.from_address.trim().to_ascii_lowercase();
        let other = !from.is_empty() && !is_mine(&from, mine);
        let same_thread = convs.contains(&m.conversation_id.as_str())
            || (!core.is_empty() && core_subject(&m.subject) == core && r.to.contains(&from));
        other && !m.is_draft && m.received > r.sent_at && same_thread
    })
}

/// What the bell says.
pub(crate) fn bell_title(r: &Reminder) -> String {
    let s = r.subject.trim();
    let s = if s.is_empty() { tr!("(no subject)") } else { s };
    tr!("No reply yet: {status}", status = s)
}

fn decode(data: &[u8]) -> Vec<Reminder> {
    match serde_json::from_slice::<Vec<Reminder>>(data) {
        Ok(mut l) => {
            l.truncate(MAX_REMINDERS);
            l
        }
        Err(e) => {
            tracing::warn!("reply reminders not readable, they start empty: {e}");
            Vec::new()
        }
    }
}

fn load(st: &store::Store) -> Vec<Reminder> {
    match st.get_kv(KV_KEY) {
        Ok(Some((data, _))) => decode(&data),
        Ok(None) => Vec::new(),
        Err(e) => {
            tracing::warn!("reply reminders not loaded: {e}");
            Vec::new()
        }
    }
}

/// true when the list is in the cache now
fn save(st: &mut store::Store, list: &[Reminder]) -> bool {
    let res = serde_json::to_vec(list)
        .map_err(anyhow::Error::from)
        .and_then(|b| {
            st.put_kv(KV_KEY, &b, chrono::Utc::now().timestamp())
                .map_err(anyhow::Error::from)
        });
    match res {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("reply reminders not saved: {e:#}");
            false
        }
    }
}

/// The mails that can say something about a reminder: its conversation and the ones
/// with its subject.
/// None when the cache could not answer: then nobody knows if a reply came.
fn candidates(st: &store::Store, r: &Reminder) -> Option<Vec<MessageSummary>> {
    let mut out: Vec<MessageSummary> = Vec::new();
    if !r.conversation.is_empty() {
        match st.conversation(&r.conversation) {
            Ok(found) => out.extend(found),
            Err(e) => {
                tracing::warn!("reply reminder: conversation lookup failed: {e:#}");
                return None;
            }
        }
    }
    // the subject as written: sqlite LIKE ignores case only for ascii, a lower case
    // "één" would miss "Één". find_sent and has_reply compare it exact after.
    let core = strip_prefixes(&r.subject);
    if !core.is_empty() {
        match st.search_in(core, None, SEARCH_LIMIT) {
            Ok(found) => out.extend(found),
            Err(e) => {
                tracing::warn!("reply reminder: subject search failed: {e:#}");
                return None;
            }
        }
    }
    Some(out)
}

/// A reminder that is not in the cache yet (the cache was busy when the send finished).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pending {
    pub account: String,
    /// the answered mail of a reply: its conversation is looked up when it is written
    pub reply_to: Option<String>,
    pub reminder: Reminder,
}

/// The queue with one more, bounded: the oldest goes when it is full.
pub(crate) fn with_pending(list: &[Pending], p: Pending) -> Vec<Pending> {
    let mut out: Vec<Pending> = list.to_vec();
    out.push(p);
    let over = out.len().saturating_sub(MAX_REMINDERS);
    if over > 0 {
        tracing::warn!("reply reminder queue full, {over} oldest dropped");
    }
    out.split_off(over)
}

/// The waiting ones of one account into its cache. False when the save failed.
fn write_pending(st: &mut store::Store, waiting: &[&Pending]) -> bool {
    let list = waiting.iter().fold(load(st), |list, p| {
        let mut r = p.reminder.clone();
        if let Some(id) = &p.reply_to {
            r.conversation = st
                .message(id)
                .ok()
                .flatten()
                .map(|m| m.conversation_id)
                .unwrap_or_default();
        }
        with_reminder(&list, r)
    });
    save(st, &list)
}

impl Shell {
    /// After a send went well: keep its reminder, when it asked one. No context needed,
    /// the quit path calls it too. The ui thread does not wait for the cache: busy, then
    /// it waits in memory and the minute tick (or the quit) writes it.
    pub(crate) fn add_reply_reminder(&mut self, account: &str, kind: &ComposeKind, draft: &Draft) {
        let Some(reminder) = reminder_for(kind, draft, "", chrono::Utc::now().timestamp()) else {
            return;
        };
        let reply_to = match kind {
            ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) => Some(id.clone()),
            _ => None,
        };
        let p = Pending {
            account: account.to_owned(),
            reply_to,
            reminder,
        };
        self.pending_reminders = with_pending(&self.pending_reminders, p);
        self.flush_reply_reminders(false);
    }

    /// The queued reminders into the caches of their accounts. `wait`: take the lock
    /// even when a sync has it (only on quit, after that there is no next time).
    pub(crate) fn flush_reply_reminders(&mut self, wait: bool) {
        if self.pending_reminders.is_empty() {
            return;
        }
        let mut accounts: Vec<String> = self
            .pending_reminders
            .iter()
            .map(|p| p.account.clone())
            .collect();
        accounts.sort();
        accounts.dedup();
        let mut done: Vec<String> = Vec::new();
        for account in accounts {
            let Some(store) = self.store_for(&account) else {
                tracing::warn!("reply reminder of {account} not kept: no cache");
                done.push(account);
                continue;
            };
            // Err(true): the lock is broken (a panic while it was held), Err(false): busy
            let guard = if wait {
                store.lock().map_err(|_| true)
            } else {
                store
                    .try_lock()
                    .map_err(|e| matches!(e, std::sync::TryLockError::Poisoned(_)))
            };
            let mut st = match guard {
                Ok(g) => g,
                // a sync has it: the next minute again
                Err(false) => continue,
                Err(true) => {
                    tracing::warn!(
                        "reply reminder of {account} not kept: the cache lock is broken"
                    );
                    done.push(account);
                    continue;
                }
            };
            let waiting: Vec<&Pending> = self
                .pending_reminders
                .iter()
                .filter(|p| p.account == account)
                .collect();
            // a failed save stays queued, the next tick tries again
            if write_pending(&mut st, &waiting) {
                done.push(account);
            }
        }
        self.pending_reminders
            .retain(|p| !done.contains(&p.account));
    }

    /// The minute tick: due reminders of every account, into the bell when nobody replied.
    /// An account is only judged after it synced in this run: closed or offline, the
    /// cache does not know the replies yet.
    pub(crate) fn reply_reminder_tick(&mut self, cx: &mut gpui::Context<Self>) {
        self.flush_reply_reminders(false);
        let now = chrono::Utc::now().timestamp();
        let accounts: Vec<(String, i64)> = std::iter::once(self.active_id.clone())
            .chain(self.others.iter().map(|o| o.id.clone()))
            .filter_map(|a| self.synced_this_run.get(&a).map(|at| (a, *at)))
            .collect();
        for (account, synced_at) in accounts {
            let mut mine = self.own_addresses(&account);
            if let Some(list) = self.settings.mail.send_from.get(&account) {
                mine.extend(list.iter().map(|s| settings::sender_address(s)));
            }
            if account == crate::accounts::PRIMARY
                && let Some(a) = &self.settings.general.account
            {
                mine.push(a.to_ascii_lowercase());
            }
            let Some(store) = self.store_for(&account) else {
                continue;
            };
            let due: Vec<(Reminder, Option<String>)> = {
                // a sync holds the cache now: the next minute, the ui thread does not wait
                let mut st = match store.try_lock() {
                    Ok(g) => g,
                    Err(std::sync::TryLockError::WouldBlock) => continue,
                    Err(std::sync::TryLockError::Poisoned(_)) => {
                        tracing::warn!(
                            "reply reminders of {account} skipped: the cache lock is broken"
                        );
                        continue;
                    }
                };
                // only what was due before the last good sync: the cache knows those replies
                let (due, mut rest) = split_due(load(&st), now.min(synced_at));
                if due.is_empty() {
                    continue;
                }
                // a lookup that fails keeps its reminder for later, never a false bell
                let mut judged = Vec::new();
                for r in due {
                    match candidates(&st, &r) {
                        Some(mails) => judged.push((r, mails)),
                        None => rest.push(r),
                    }
                }
                // not saved: they stay in the cache, judging them now gives them twice
                if !save(&mut st, &rest) {
                    continue;
                }
                judged
                    .into_iter()
                    .filter_map(|(r, mails)| {
                        let sent = find_sent(&r, &mails, &mine);
                        if has_reply(&r, sent, &mails, &mine) {
                            tracing::info!("reply reminder dropped, a reply came");
                            return None;
                        }
                        let open = sent.map(|m| m.id.clone()).or_else(|| r.original.clone());
                        Some((r, open))
                    })
                    .collect()
            };
            for (r, open) in due {
                self.bell_no_reply(&r, open, cx);
            }
        }
    }

    fn bell_no_reply(&mut self, r: &Reminder, open: Option<String>, cx: &mut gpui::Context<Self>) {
        let who = match r.to.split_first() {
            None => String::new(),
            Some((first, [])) => tr!("To {first}", first = first),
            Some((first, rest)) => tr!("To {first} +{n} more", first = first, n = rest.len()),
        };
        let item = BellItem {
            when: chrono::Utc::now().timestamp(),
            title: bell_title(r),
            text: who,
            // the sent mail, else the answered one; empty: the bell only shows it
            target: BellTarget::Mail(open.unwrap_or_default()),
            mention: false,
            from_address: None,
        };
        self.bell.push(item.clone());
        self.toast(item, None, None, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn draft(subject: &str, remind: Option<i64>) -> Draft {
        Draft {
            to: vec!["Ann <ann@x.com>".into()],
            cc: vec!["bob@x.com".into(), "not an address".into()],
            subject: subject.into(),
            remind_at: remind,
            ..Default::default()
        }
    }

    fn mail(id: &str, subject: &str, from: &str, received: i64, conv: &str) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            subject: subject.into(),
            from_address: from.into(),
            received,
            conversation_id: conv.into(),
            ..Default::default()
        }
    }

    fn mine() -> Vec<String> {
        vec!["me@x.com".into()]
    }

    #[test]
    fn subjects_lose_their_prefixes() {
        assert_eq!(core_subject("RE: Fw: AW:  Budget 2027"), "budget 2027");
        assert_eq!(core_subject("Budget"), "budget");
        assert_eq!(core_subject("re:"), "");
        assert_eq!(core_subject("Reply needed"), "reply needed");
    }

    #[test]
    fn a_reminder_is_made_only_when_asked() {
        let k = ComposeKind::New;
        assert_eq!(reminder_for(&k, &draft("Hi", None), "", NOW), None);
        let r = reminder_for(&k, &draft("Hi", Some(NOW + DAY)), "", NOW).unwrap();
        assert_eq!(r.due, NOW + DAY);
        assert_eq!(r.sent_at, NOW);
        assert_eq!(r.to, vec!["ann@x.com".to_owned(), "bob@x.com".to_owned()]);
        // too far ahead: nonsense, no reminder
        let far = NOW + crate::compose::MAX_REMIND_AHEAD + 10;
        assert_eq!(reminder_for(&k, &draft("Hi", Some(far)), "", NOW), None);
        // a mail for later with a reminder before its time: counted from the send
        let mut later = draft("Hi", Some(NOW + 60));
        later.send_at = Some(NOW + 3600);
        let r = reminder_for(&k, &later, "", NOW).unwrap();
        assert_eq!((r.sent_at, r.due), (NOW + 3600, NOW + 3600 + DAY));
        // a reply keeps the conversation, a forward not
        let r = reminder_for(
            &ComposeKind::Reply("o".into()),
            &draft("Hi", Some(NOW + 9)),
            "c1",
            NOW,
        )
        .unwrap();
        assert_eq!(
            (r.conversation.as_str(), r.original.as_deref()),
            ("c1", Some("o"))
        );
        let r = reminder_for(
            &ComposeKind::Forward("o".into()),
            &draft("Hi", Some(NOW + 9)),
            "c1",
            NOW,
        )
        .unwrap();
        assert_eq!(r.conversation, "");
    }

    #[test]
    fn the_list_stays_bounded_and_splits_on_time() {
        // other send times: the same mail twice is folded to one
        let r = |due: i64| Reminder {
            subject: "s".into(),
            to: vec![],
            sent_at: due - 1000,
            due,
            conversation: String::new(),
            original: None,
        };
        let mut list = Vec::new();
        for i in 0..(MAX_REMINDERS as i64 + 5) {
            list = with_reminder(&list, r(NOW + 1000 - i));
        }
        assert_eq!(list.len(), MAX_REMINDERS);
        // the latest ones went
        assert!(list.iter().all(|x| x.due <= NOW + 1000 - 5));
        let (due, rest) = split_due(vec![r(NOW - 1), r(NOW), r(NOW + 1)], NOW);
        assert_eq!((due.len(), rest.len()), (2, 1));
        // a broken blob is no crash
        assert!(decode(b"not json").is_empty());
        let blob = serde_json::to_vec(&list).unwrap();
        assert_eq!(decode(&blob).len(), MAX_REMINDERS);
    }

    #[test]
    fn a_reply_in_the_conversation_drops_it() {
        let r = reminder_for(
            &ComposeKind::New,
            &draft("Budget", Some(NOW + DAY)),
            "",
            NOW,
        )
        .unwrap();
        let sent = mail("s1", "Budget", "ME@x.com", NOW + 5, "c9");
        // only my own mail: no reply
        let mails = vec![sent.clone()];
        let found = find_sent(&r, &mails, &mine());
        assert_eq!(found.map(|m| m.id.as_str()), Some("s1"));
        assert!(!has_reply(&r, found, &mails, &mine()));
        // an answer in the conversation, other subject even
        let mails = vec![sent.clone(), mail("a", "Ok!", "zed@y.com", NOW + 100, "c9")];
        assert!(has_reply(
            &r,
            find_sent(&r, &mails, &mine()),
            &mails,
            &mine()
        ));
        // the same subject from someone it went to, no conversation known
        let mails = vec![mail("a", "RE: Budget", "bob@x.com", NOW + 100, "")];
        assert!(has_reply(&r, None, &mails, &mine()));
        // the same subject from a stranger, or from before the send: no reply
        let mails = vec![
            mail("a", "RE: Budget", "stranger@y.com", NOW + 100, ""),
            mail("b", "RE: Budget", "bob@x.com", NOW - 100, ""),
        ];
        assert!(!has_reply(&r, None, &mails, &mine()));
        // a draft of the other side does not count
        let mut d = mail("a", "RE: Budget", "bob@x.com", NOW + 100, "");
        d.is_draft = true;
        assert!(!has_reply(&r, None, &[d], &mine()));
    }

    #[test]
    fn the_sent_mail_is_the_one_near_the_send_time() {
        let r = reminder_for(&ComposeKind::New, &draft("Hi", Some(NOW + DAY)), "", NOW).unwrap();
        let mails = vec![
            mail("old", "Hi", "me@x.com", NOW - DAY, "c1"),
            mail("new", "Hi", "me@x.com", NOW + 30, "c2"),
            mail("other", "Hi", "ann@x.com", NOW + 10, "c3"),
        ];
        assert_eq!(
            find_sent(&r, &mails, &mine()).map(|m| m.id.as_str()),
            Some("new")
        );
        assert_eq!(bell_title(&r), "No reply yet: Hi");
    }

    #[test]
    fn non_ascii_subjects_keep_their_case_for_the_search() {
        assert_eq!(strip_prefixes("RE: AW:  Één afspraak "), "Één afspraak");
        assert_eq!(strip_prefixes("Fwd:Überweisung"), "Überweisung");
        assert_eq!(strip_prefixes("Ré: déjà vu"), "Ré: déjà vu");
        assert_eq!(strip_prefixes("  "), "");
        assert_eq!(core_subject("RE: Één afspraak"), "één afspraak");
    }

    #[test]
    fn the_same_mail_is_kept_once() {
        let r = |subject: &str, sent_at, due| Reminder {
            subject: subject.into(),
            to: vec!["ann@x.com".into()],
            sent_at,
            due,
            conversation: String::new(),
            original: None,
        };
        let list = with_reminder(&[], r("Hi", NOW, NOW + DAY));
        // a second write of the same send: one, the newest due
        let list = with_reminder(&list, r("Hi", NOW, NOW + 2 * DAY));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].due, NOW + 2 * DAY);
        // other time, other subject or other people: kept
        let list = with_reminder(&list, r("Hi", NOW + 1, NOW + DAY));
        let list = with_reminder(&list, r("Ho", NOW, NOW + DAY));
        let mut other = r("Hi", NOW, NOW + DAY);
        other.to = vec!["bob@x.com".into()];
        let list = with_reminder(&list, other);
        assert_eq!(list.len(), 4);
    }

    #[test]
    fn the_queue_stays_bounded() {
        let p = |i: i64| Pending {
            account: "a".into(),
            reply_to: None,
            reminder: Reminder {
                subject: "s".into(),
                to: vec![],
                sent_at: NOW + i,
                due: NOW + DAY,
                conversation: String::new(),
                original: None,
            },
        };
        let mut q = Vec::new();
        for i in 0..(MAX_REMINDERS as i64 + 3) {
            q = with_pending(&q, p(i));
        }
        assert_eq!(q.len(), MAX_REMINDERS);
        // the oldest went
        assert_eq!(q[0].reminder.sent_at, NOW + 3);
    }
}
