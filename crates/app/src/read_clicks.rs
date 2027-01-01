// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Read and unread clicks on mails: the cache changes at once, the server answers later and
//! can say no. With more clicks on the same mail the answers come in any order, so what the
//! server has is only known when they are all there.

use lang::tr;
use std::collections::{BTreeMap, HashMap, HashSet};

use gpui::Context;
use store::PendingOp;

use crate::pending::Sent;
use crate::row_owner::{Target, changes_for};
use crate::state::Shell;

/// The clicks on one mail that wait for there answer.
struct Waiting {
    newest: u64,
    open: usize,
    /// what the server has as far as we know, and the click that did that (0: none yet)
    server: bool,
    server_click: u64,
    /// the newest click is refused, with the state it asked for
    refused: Option<bool>,
}

#[derive(Default)]
pub(crate) struct ReadClicks {
    count: u64,
    waiting: HashMap<Target, Waiting>,
}

impl ReadClicks {
    /// `was`: how the mail is in the cache before this click.
    fn click(&mut self, on: &Target, was: bool) -> u64 {
        self.count += 1;
        let count = self.count;
        // with a click still open the cache is ahead of the server, the first `was` counts
        let w = self.waiting.entry(on.clone()).or_insert(Waiting {
            newest: count,
            open: 0,
            server: was,
            server_click: 0,
            refused: None,
        });
        w.newest = count;
        w.open += 1;
        w.refused = None;
        count
    }

    /// The answer of one click. With the last one gives the state that has to go back, None
    /// when the cache is right.
    fn answered(&mut self, on: &Target, click: u64, read: bool, refused: bool) -> Option<bool> {
        let w = self.waiting.get_mut(on)?;
        if !refused && click > w.server_click {
            w.server = read;
            w.server_click = click;
        }
        if refused && click == w.newest {
            w.refused = Some(read);
        }
        w.open = w.open.saturating_sub(1);
        if w.open > 0 {
            return None;
        }
        let w = self.waiting.remove(on)?;
        w.refused.filter(|r| *r != w.server)
    }
}

/// The server refused this read mark. Only back when the mail still has it: the user can have
/// changed it again while the server was busy.
fn read_refused(s: &mut store::Store, id: &str, read: bool) -> store::Result<()> {
    match s.message(id)? {
        Some(m) if m.is_read == read => s.set_read(id, !read),
        _ => Ok(()),
    }
}

impl Shell {
    /// Read or unread for these mails, each in the cache and on the server of its account.
    pub(crate) fn mark_read_on(&mut self, on: &[Target], read: bool, cx: &mut Context<Self>) {
        // per account: a mixed list only tells what the open account refused
        let mut per_account: BTreeMap<&str, Vec<(Target, u64)>> = BTreeMap::new();
        // the demo has no server that answers
        for t in on.iter().filter(|_| !self.demo) {
            let Some(store) = self.store_for(&t.account) else { continue };
            let was = store
                .lock()
                .ok()
                .and_then(|s| s.message(&t.id).ok().flatten())
                .map_or(!read, |m| m.is_read);
            let click = self.read_clicks.click(t, was);
            per_account.entry(&t.account).or_default().push((t.clone(), click));
        }
        self.local_each(on, |s, id| s.set_read(id, read));
        self.refresh_lists(cx);
        for clicks in per_account.into_values() {
            let mails: Vec<Target> = clicks.iter().map(|(t, _)| t.clone()).collect();
            self.send_changes(
                tr!("Marking read"),
                changes_for(&mails, &PendingOp::Read(read)),
                move |shell, sent, cx| shell.read_answers(&clicks, read, &sent, cx),
                cx,
            );
        }
    }

    /// Refused by the server: the cache says what the server has again, else the list and the
    /// count of the folder do not agree.
    fn read_answers(&mut self, clicks: &[(Target, u64)], read: bool, sent: &Sent, cx: &mut Context<Self>) {
        let refused: HashSet<&str> = sent.refused.iter().map(|(id, _)| id.as_str()).collect();
        let (mut was_read, mut was_unread) = (Vec::new(), Vec::new());
        for (t, click) in clicks {
            match self.read_clicks.answered(t, *click, read, refused.contains(t.id.as_str())) {
                Some(true) => was_read.push(t.clone()),
                Some(false) => was_unread.push(t.clone()),
                None => {}
            }
        }
        if was_read.is_empty() && was_unread.is_empty() {
            return;
        }
        self.local_each(&was_read, |s, id| read_refused(s, id, true));
        self.local_each(&was_unread, |s, id| read_refused(s, id, false));
        self.refresh_lists(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(account: &str) -> Target {
        Target { account: account.into(), id: "1".into() }
    }

    #[test]
    fn a_refused_click_goes_back() {
        let mut c = ReadClicks::default();
        let (a, b) = (c.click(&on("a"), false), c.click(&on("b"), false));
        assert_eq!(c.answered(&on("a"), a, true, true), Some(true));
        // the same id of an other account is an other mail
        assert_eq!(c.answered(&on("b"), b, true, false), None);
        assert!(c.waiting.is_empty(), "nothing stays behind");
    }

    #[test]
    fn a_mail_that_had_it_already_stays() {
        let mut c = ReadClicks::default();
        let click = c.click(&on("a"), true);
        assert_eq!(c.answered(&on("a"), click, true, true), None);
    }

    /// Unread mail, read then unread, both refused: the server still has it unread.
    #[test]
    fn two_refused_clicks_in_any_order() {
        for first_answers_first in [true, false] {
            let mut c = ReadClicks::default();
            let (one, two) = (c.click(&on("a"), false), c.click(&on("a"), true));
            let mut answers = [(one, true), (two, false)];
            if !first_answers_first {
                answers.reverse();
            }
            let back: Vec<_> = answers.iter().map(|(n, read)| c.answered(&on("a"), *n, *read, true)).collect();
            assert_eq!(back, [None, None]);
            assert!(c.waiting.is_empty());
        }
    }

    /// Read goes well, unread is refused: the server has it read.
    #[test]
    fn only_the_newest_refused_goes_back_to_the_one_before() {
        for first_answers_first in [true, false] {
            let mut c = ReadClicks::default();
            let (one, two) = (c.click(&on("a"), false), c.click(&on("a"), true));
            let mut answers = [(one, true, false), (two, false, true)];
            if !first_answers_first {
                answers.reverse();
            }
            let back: Vec<_> = answers.iter().map(|(n, read, no)| c.answered(&on("a"), *n, *read, *no)).collect();
            assert_eq!(back, [None, Some(false)]);
        }
    }

    /// Read, unread, read: all refused, or only the first one.
    #[test]
    fn three_clicks() {
        let run = |no: [bool; 3], order: [usize; 3]| {
            let mut c = ReadClicks::default();
            let clicks = [c.click(&on("a"), false), c.click(&on("a"), true), c.click(&on("a"), false)];
            let read = [true, false, true];
            order.iter().filter_map(|i| c.answered(&on("a"), clicks[*i], read[*i], no[*i])).collect::<Vec<_>>()
        };
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
            assert_eq!(run([true, true, true], order), [true]);
            assert_eq!(run([true, false, false], order), [] as [bool; 0]);
            assert_eq!(run([false, false, true], order), [true]);
        }
    }

    #[test]
    fn a_refused_read_mark_does_not_undo_a_newer_one() {
        let mut s = store::Store::open_in_memory().unwrap();
        s.upsert_messages(&[outlook_core::MessageSummary { id: "a".into(), ..Default::default() }]).unwrap();
        let is_read = |s: &store::Store| s.message("a").unwrap().unwrap().is_read;
        s.set_read("a", true).unwrap();
        read_refused(&mut s, "a", true).unwrap();
        assert!(!is_read(&s));
        // changed by something else meanwhile: stays
        read_refused(&mut s, "a", true).unwrap();
        assert!(!is_read(&s));
        s.set_read("a", true).unwrap();
        read_refused(&mut s, "a", false).unwrap();
        assert!(is_read(&s));
        read_refused(&mut s, "unknown", true).unwrap();
    }
}
