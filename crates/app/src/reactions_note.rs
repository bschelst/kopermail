// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Ann reacted 👍 to your message ...": like outlook, a notification when a mail I sent
//! gets a new reaction. The Sent Items sync asks the reaction count of each mail, the
//! last seen count is kept in the store; when it went up the summary of that mail
//! says who and what. The first run only remembers (no pile of old reactions).

use lang::tr;
use std::collections::HashMap;

use gpui::Context;
use mail::SentReactionCount;
use mail::reactions::{ReactionKind, Reactor};
use serde::{Deserialize, Serialize};

use crate::bell::{BellItem, BellTarget};
use crate::state::Shell;

const KV_KEY: &str = "sent-reactions";
/// only mail of the last two weeks, like outlook
const LOOK_BACK_SECS: i64 = 14 * 24 * 3600;
/// at most this many summaries asked per sync
const MAX_FETCHES: usize = 3;
/// at most this many notes per mail per sync
const MAX_NOTES: usize = 3;
/// remembered people per mail
const MAX_KEYS: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SeenMail {
    /// the count of the last sync
    pub c: u32,
    /// who reacted with what, as "address|kind", known after a summary was read
    #[serde(default)]
    pub k: Vec<String>,
    /// when the mail was sent (unix seconds), 0 for a state of a older version
    #[serde(default)]
    pub s: i64,
}

/// remembered mails at most, the newest stay
const MAX_SEEN: usize = 1000;

pub(crate) type Seen = HashMap<String, SeenMail>;

/// The mails whose count went up since last time, newest first, recent ones only.
pub(crate) fn grown(seen: &Seen, now: &[SentReactionCount], at: i64) -> Vec<SentReactionCount> {
    let mut out: Vec<SentReactionCount> = now
        .iter()
        .filter(|m| at - m.sent <= LOOK_BACK_SECS)
        .filter(|m| seen.get(&m.id).map_or(m.count > 0, |s| m.count > s.c))
        .cloned()
        .collect();
    out.sort_by_key(|m| std::cmp::Reverse(m.sent));
    out.truncate(MAX_FETCHES);
    out
}

/// The new state: every mail of the list with its count, the known people kept.
/// A mail that is not in this list stays remembered while it is young: the sync reads
/// only the newest sent mails, and a mail that fell out and came back again was taken
/// for new and gave the same note again and again. Old ones go, so it never grows.
pub(crate) fn next_seen(seen: &Seen, now: &[SentReactionCount], at: i64) -> Seen {
    let mut out: Seen = seen
        .iter()
        .filter(|(_, s)| s.s == 0 || at - s.s <= 2 * LOOK_BACK_SECS)
        .map(|(id, s)| (id.clone(), s.clone()))
        .collect();
    for m in now {
        let k = seen.get(&m.id).map(|s| s.k.clone()).unwrap_or_default();
        out.insert(m.id.clone(), SeenMail { c: m.count, k, s: m.sent });
    }
    if out.len() > MAX_SEEN {
        let mut all: Vec<(String, SeenMail)> = out.into_iter().collect();
        all.sort_by_key(|(_, s)| std::cmp::Reverse(s.s));
        all.truncate(MAX_SEEN);
        out = all.into_iter().collect();
    }
    out
}

fn key_of(r: &Reactor) -> String {
    format!("{}|{}", r.address.to_ascii_lowercase(), r.kind.name())
}

/// The reactions not seen before and not of me, newest first, at most `room`.
pub(crate) fn new_people<'a>(
    who: &'a [Reactor],
    known: &[String],
    me: &str,
    room: usize,
) -> Vec<&'a Reactor> {
    let mut out: Vec<&Reactor> = who
        .iter()
        .filter(|r| me.is_empty() || !r.address.eq_ignore_ascii_case(me))
        .filter(|r| !known.contains(&key_of(r)))
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.at.unwrap_or(0)));
    out.truncate(room.min(MAX_NOTES));
    out
}

/// The text of the note, like outlook.
pub(crate) fn note_text(name: &str, kind: Option<ReactionKind>, subject: &str) -> String {
    let who = if name.trim().is_empty() {
        tr!("Someone")
    } else {
        name.trim()
    };
    let subject: String = subject.chars().take(120).collect();
    match kind {
        Some(k) => tr!("{who} reacted {emoji} to your message {subject}", who = who, emoji = k.emoji(), subject = subject),
        None => tr!("{who} reacted to your message {subject}", who = who, subject = subject),
    }
}

/// Title and line of the card. Without a name (the list of who could not be read) the
/// mail subject is the title, else the card said only "Reaction" and you saw not on what.
pub(crate) fn card_texts(
    name: &str,
    kind: Option<ReactionKind>,
    subject: &str,
) -> (String, String) {
    let name = name.trim();
    if !name.is_empty() {
        // the name is the title of the card already
        let short = note_text("", kind, subject).replacen(tr!("Someone reacted"), tr!("Reacted"), 1);
        return (name.to_owned(), short);
    }
    let subject: String = subject.trim().chars().take(120).collect();
    let line = match kind {
        Some(k) => tr!("Someone reacted {emoji} to your mail", emoji = k.emoji()),
        None => tr!("Someone reacted to your mail (who is not known yet)").to_owned(),
    };
    if subject.is_empty() {
        (tr!("Reaction").to_owned(), line)
    } else {
        (subject, line)
    }
}

impl Shell {
    fn load_seen(&self) -> Option<Seen> {
        let (raw, _) = self.store.lock().ok()?.get_kv(KV_KEY).ok()??;
        serde_json::from_slice(&raw).ok()
    }

    fn save_seen(&self, seen: &Seen) {
        let Ok(raw) = serde_json::to_vec(seen) else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        if let Ok(mut s) = self.store.lock()
            && let Err(e) = s.put_kv(KV_KEY, &raw, now)
        {
            tracing::debug!("reactions seen not kept: {e}");
        }
    }

    /// After a sync of a work account: notes for new reactions on my sent mail.
    pub(crate) fn check_sent_reactions(
        &mut self,
        counts: Vec<SentReactionCount>,
        synced_id: &str,
        cx: &mut Context<Self>,
    ) {
        // an other account got opened while the sync ran: these counts are not of the
        // store and the session that are open now, they would mix the two up
        if synced_id != self.active_id {
            return;
        }
        let at = chrono::Utc::now().timestamp();
        let Some(seen) = self.load_seen() else {
            // first time: only remember, no notes for what was there already
            self.save_seen(&next_seen(&Seen::new(), &counts, at));
            return;
        };
        let up = grown(&seen, &counts, at);
        let next = next_seen(&seen, &counts, at);
        self.save_seen(&next);
        let n = &self.settings.notifications;
        if up.is_empty() || (!n.enabled && !n.in_app) || !self.mail_may_notify(&self.active_id) {
            return;
        }
        let Some(h) = self.handle.clone() else {
            return;
        };
        for m in up {
            let old = seen.get(&m.id).cloned().unwrap_or_default();
            let id = m.id.clone();
            let job = self.rt.spawn({
                let h = h.clone();
                async move { mail::reactions::fetch(&h, &id).await }
            });
            cx.spawn(async move |this, cx| {
                let got = match job.await {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => {
                        // info: else a note without name left no trace why
                        tracing::info!("who reacted on a sent mail not read: {e:#}");
                        None
                    }
                    Err(_) => None,
                };
                let _ = this.update(cx, |s, cx| s.reacted(&m, &old, got, cx));
            })
            .detach();
        }
    }

    /// The summary of a sent mail came: a note per new person, the people remembered.
    fn reacted(
        &mut self,
        m: &SentReactionCount,
        old: &SeenMail,
        got: Option<mail::reactions::Reactions>,
        cx: &mut Context<Self>,
    ) {
        let room = m.count.saturating_sub(old.c) as usize;
        let me = self.active_address();
        let who = got.map(|r| r.who).unwrap_or_default();
        let fresh: Vec<(String, Option<ReactionKind>, Option<String>)> =
            new_people(&who, &old.k, &me, room)
                .into_iter()
                .map(|r| (r.name.clone(), Some(r.kind), Some(r.address.clone())))
                .collect();
        // the summary could not be read: one plain note, the count did go up
        let fresh = if fresh.is_empty() && who.is_empty() {
            vec![(String::new(), None, None)]
        } else {
            fresh
        };
        if let Some(mut seen) = self.load_seen()
            && let Some(e) = seen.get_mut(&m.id)
        {
            e.k = who.iter().map(key_of).take(MAX_KEYS).collect();
            self.save_seen(&seen);
        }
        for (name, kind, addr) in fresh {
            self.reaction_note(&name, kind, addr, &m.id, &m.subject, cx);
        }
    }

    /// Bell, card and desktop notification for one reaction.
    pub(crate) fn reaction_note(
        &mut self,
        name: &str,
        kind: Option<ReactionKind>,
        address: Option<String>,
        mail_id: &str,
        subject: &str,
        cx: &mut Context<Self>,
    ) {
        let text = note_text(name, kind, subject);
        let (title, short) = card_texts(name, kind, subject);
        let item = BellItem {
            when: chrono::Utc::now().timestamp(),
            title,
            text: short,
            target: BellTarget::Mail(mail_id.to_owned()),
            mention: false,
            from_address: address.filter(|a| !a.is_empty()),
        };
        self.bell.push(item.clone());
        self.toast(item, None, None, cx);
        let n = &self.settings.notifications;
        // the demo never puts a note on the real desktop
        if !n.enabled || self.demo {
            return;
        }
        // locked: who and about what stays off the desktop
        let body = if self.lock.locked {
            tr!("New reaction").to_owned()
        } else {
            text
        };
        let mut note = notify_rust::Notification::new();
        crate::note_icon::apply(&mut note);
        note.appname(settings::DISPLAY_NAME).summary(&body);
        if n.sound {
            note.sound_name(::settings::sound_for_os(&n.sound_name));
        }
        if let Err(e) = note.show() {
            tracing::debug!("no desktop notification: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: &str, sent: i64, count: u32) -> SentReactionCount {
        SentReactionCount {
            id: id.into(),
            subject: "S".into(),
            sent,
            count,
        }
    }

    fn r(addr: &str, kind: ReactionKind, at: i64) -> Reactor {
        Reactor {
            name: addr.into(),
            address: addr.into(),
            kind,
            at: Some(at),
        }
    }

    #[test]
    fn only_grown_recent_ones() {
        let now = 100 * 24 * 3600;
        let mut seen = Seen::new();
        seen.insert("a".into(), SeenMail { c: 1, ..Default::default() });
        seen.insert("b".into(), SeenMail { c: 2, ..Default::default() });
        let list = [
            c("a", now - 10, 2),                   // up
            c("b", now - 10, 2),                   // same
            c("new", now - 5, 1),                  // a new sent mail with one already
            c("old", now - LOOK_BACK_SECS - 1, 9), // too old
            c("zero", now, 0),
        ];
        let ids: Vec<String> = grown(&seen, &list, now).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["new", "a"]);
        // at most a few
        let many: Vec<_> = (0..10).map(|i| c(&format!("m{i}"), now, 1)).collect();
        assert_eq!(grown(&Seen::new(), &many, now).len(), MAX_FETCHES);
    }

    #[test]
    fn next_seen_keeps_people_and_young_mails_that_fell_out() {
        let now = 100 * 24 * 3600;
        let mut seen = Seen::new();
        seen.insert(
            "a".into(),
            SeenMail {
                c: 1,
                k: vec!["x|Like".into()],
                s: now - 10,
            },
        );
        let young = SeenMail {
            c: 1,
            k: vec![],
            s: now - 3 * 24 * 3600,
        };
        seen.insert("young".into(), young.clone());
        let old = SeenMail {
            s: now - 3 * LOOK_BACK_SECS,
            ..young.clone()
        };
        seen.insert("old".into(), old);
        let next = next_seen(&seen, &[c("a", now - 10, 3)], now);
        assert_eq!(next.len(), 2);
        assert_eq!(
            next["a"],
            SeenMail {
                c: 3,
                k: vec!["x|Like".into()],
                s: now - 10,
            }
        );
        assert_eq!(next["young"], young);
        // the bug: it came back in the list and was taken for new, a note each time
        let back = next_seen(&next, &[c("young", now - 3 * 24 * 3600, 1)], now);
        assert!(grown(&next, &[c("young", now - 3 * 24 * 3600, 1)], now).is_empty());
        assert_eq!(back["young"].c, 1);
    }

    #[test]
    fn new_people_without_me_newest_first() {
        let who = [
            r("ann@x", ReactionKind::Like, 1),
            r("Me@X", ReactionKind::Like, 5),
            r("bob@x", ReactionKind::Heart, 3),
        ];
        let known = vec!["ann@x|Like".to_owned()];
        let got = new_people(&who, &known, "me@x", 5);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].address, "bob@x");
        // no room (the count did not go up by that much)
        assert!(new_people(&who, &[], "me@x", 0).is_empty());
        let got = new_people(&who, &[], "", 2);
        assert_eq!(got[0].address, "Me@X");
    }

    #[test]
    fn card_without_name_shows_the_mail() {
        let (t, l) = card_texts("", None, " Plan for Q1 ");
        assert_eq!(t, "Plan for Q1");
        assert!(l.starts_with("Someone reacted"));
        assert_eq!(card_texts(" ", None, "").0, "Reaction");
        let (t, l) = card_texts("Ann", Some(ReactionKind::Like), "Plan");
        assert_eq!(t, "Ann");
        assert_eq!(l, "Reacted 👍 to your message Plan");
    }

    #[test]
    fn note_texts() {
        assert_eq!(
            note_text("Ann", Some(ReactionKind::Like), "Plan"),
            "Ann reacted 👍 to your message Plan"
        );
        assert_eq!(
            note_text(" ", None, "Plan"),
            "Someone reacted to your message Plan"
        );
        assert_eq!(
            note_text("A", None, &"x".repeat(500)).len(),
            "A reacted to your message ".len() + 120
        );
    }
}
