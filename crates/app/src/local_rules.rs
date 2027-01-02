// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Rules and Focused/Other for imap, pop and gmail accounts. They run here, after a
//! sync, on the new mail of the Inbox, once per mail (the cache keeps a mark). The
//! actions go the normal way (cache first, then the server or the waiting queue).

mod translate;
mod pass;
mod edit;

use lang::{tk, tr, trc};
pub(crate) use translate::{check_local, check_local_fields, from_rule, to_rule};
use pass::{PassOut, lower_address, people, rules_notice, rules_pass};
pub(crate) use pass::{Run, facts_of};

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use gpui::{Context, StatefulInteractiveElement as _};
use mail::local_rules::{Facts, Plan, RuleSet, needs_body, needs_cc};
use mail::mailbox::{Rule, SentMe};
use outlook_core::MessageSummary;
use outlook_core::clock::unix_now as now;
use settings::{LocalRule, RuleMe};
use store::{PendingOp, Place, Store};

use crate::junk_filter::JunkPass;
use crate::pending::Change;
use crate::state::Shell;

/// What the moves of the rules and the junk filter are called.
pub(crate) const RUNNING_RULES: &str = tk!("Running rules");

/// a body is fetched for a rule only up to this size, a bigger mail uses its preview
const MAX_RULE_FETCH: u64 = 2 * 1024 * 1024;
/// bodies fetched for rules in one pass at most
const MAX_FETCH_PER_PASS: usize = 50;

impl Shell {
    /// Imap, pop and gmail: their rules and Focused/Other run here.
    pub(crate) fn is_local_account(&self, id: &str) -> bool {
        matches!(
            self.kind_of(id),
            settings::AccountKind::Imap { .. } | settings::AccountKind::Pop { .. }
        )
    }

    pub(crate) fn inbox_of(&self, account: &str) -> Option<String> {
        if account == self.active_id {
            return self.inbox_id.clone();
        }
        self.others.iter().find(|o| o.id == account)?.inbox()
    }

    /// The addresses of the account itself, for the "I'm in" conditions.
    pub(crate) fn own_addresses(&self, account: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if account == self.active_id
            && let Some((_, a)) = &self.account
        {
            out.push(a.clone());
        }
        if let Some(o) = self.others.iter().find(|o| o.id == account) {
            out.push(o.address.clone());
        }
        if let Some(e) = self.settings.accounts.iter().find(|e| e.id == account) {
            out.push(e.address.clone());
            if let settings::AccountKind::Imap { username, .. }
            | settings::AccountKind::Pop { username, .. } = &e.kind
            {
                out.push(username.clone());
            }
        }
        let mut seen = HashSet::new();
        out.into_iter()
            .filter_map(|a| lower_address(&a))
            .filter(|a| seen.insert(a.clone()))
            .collect()
    }

    /// The enabled rules of an account in their order.
    pub(crate) fn local_rules_of(&self, account: &str) -> Vec<Rule> {
        self.settings
            .local_mail
            .rules_of(account)
            .iter()
            .enumerate()
            .map(|(i, r)| to_rule(r, i))
            .filter(|r| r.enabled)
            .collect()
    }

    /// After a sync of an imap or pop account: Focused or Other for the new mails of
    /// the Inbox, then the rules on them. The first time only the focus, old mail is
    /// no new mail.
    pub(crate) fn after_local_sync(&mut self, account: &str, cx: &mut Context<Self>) {
        // every kind of account: new mail of a ignored conversation goes away
        self.ignore_after_sync(account, cx);
        if !self.is_local_account(account) {
            return;
        }
        let (Some(store), Some(inbox)) = (self.store_for(account), self.inbox_of(account)) else {
            return;
        };
        let since = self.rules_since(account, cx);
        self.classify_local(account, &store, &inbox);
        let new = store
            .lock()
            .ok()
            .and_then(|mut s| {
                if let Err(e) = s.rule_old_marks(&inbox, since) {
                    tracing::warn!("old mail not marked done for the rules: {e}");
                    return None;
                }
                let _ = s.prune_local_marks(now());
                s.unruled_in(&inbox, since, now(), store::MAX_LOCAL_PASS).ok()
            })
            .unwrap_or_default();
        let rules = self.local_rules_of(account);
        self.run_rules_on(account.to_owned(), new, rules, Run::Auto, cx);
    }

    /// From when on the rules run on their own for an account: the first local sync.
    /// Kept in the settings, so a cache clear or a new UIDVALIDITY does not make old
    /// mail look new.
    fn rules_since(&mut self, account: &str, cx: &mut Context<Self>) -> i64 {
        if let Some(t) = self.settings.local_mail.rules_since.get(account) {
            return *t;
        }
        let t = now();
        let key = account.to_owned();
        self.update_settings(
            move |st| {
                st.local_mail.rules_since.entry(key).or_insert(t);
            },
            cx,
        );
        t
    }

    /// The addresses I know (contacts, people I wrote to, myself) and the threads I
    /// wrote in.
    pub(crate) fn known_people(
        &self,
        account: &str,
        store: &Mutex<Store>,
    ) -> (HashSet<String>, HashSet<String>) {
        let mut known: HashSet<String> = self
            .people
            .list
            .iter()
            .chain(&self.people.dav)
            .flat_map(|c| c.emails.iter())
            .filter_map(|e| lower_address(e))
            .collect();
        known.extend(self.own_addresses(account));
        let Ok(s) = store.lock() else {
            return (known, HashSet::new());
        };
        let sent = s.folder_by_rank(2).ok().flatten();
        let Some((to, threads)) = sent.and_then(|f| s.recipients_and_threads(&f).ok()) else {
            return (known, HashSet::new());
        };
        known.extend(
            to.iter()
                .flat_map(|t| people(t))
                .filter_map(|p| lower_address(&p)),
        );
        (known, threads)
    }

    /// Focused or Other for the mails of the Inbox that have no mark yet.
    fn classify_local(&self, account: &str, store: &Arc<Mutex<Store>>, inbox: &str) {
        let list = store
            .lock()
            .ok()
            .and_then(|s| s.unmarked_in(inbox, store::MAX_LOCAL_PASS).ok())
            .unwrap_or_default();
        if list.is_empty() {
            return;
        }
        let (known, threads) = self.known_people(account, store);
        let Ok(mut s) = store.lock() else {
            return;
        };
        for m in &list {
            let from = m.from_address.trim().to_ascii_lowercase();
            // a faked From is nobody I know
            let faked = m.sender_auth == outlook_core::sender_auth::FAILED;
            let person = !faked
                && (known.contains(&from)
                    || (!m.conversation_id.is_empty() && threads.contains(&m.conversation_id)));
            let choice = self.settings.local_mail.sender_choice(account, &from);
            // the row has what the headers said: Other means bulk signs
            let focused = outlook_core::focus::decide(choice, person, !m.focused);
            if focused != m.focused {
                let _ = s.set_focused(&m.id, focused);
            }
        }
        let ids: Vec<String> = list.into_iter().map(|m| m.id).collect();
        if let Err(e) = s.mark_local(&ids, false, now()) {
            tracing::warn!("focus marks not kept: {e}");
        }
    }

    /// The rules on these mails. One pass per account at a time, so a second sync in
    /// the mean time does not run them twice. A body is fetched only for a rule that
    /// needs it, a mail is marked done only after a plan with all its facts.
    pub(crate) fn run_rules_on(
        &mut self,
        account: String,
        mails: Vec<MessageSummary>,
        rules: Vec<Rule>,
        run: Run,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_for(&account) else {
            return;
        };
        if mails.is_empty() || self.rules_busy.contains(&account) {
            return;
        }
        // by hand only the rules run
        let junk = run == Run::Auto && self.junk_filter_on(&account);
        if rules.is_empty() && !junk {
            if !run.marks() {
                return;
            }
            // nothing to run: done, a rule made later is for newer mail
            let ids: Vec<String> = mails.iter().map(|m| m.id.clone()).collect();
            if let Ok(mut s) = store.lock() {
                let _ = s.mark_local(&ids, true, now());
            }
            return;
        }
        self.rules_busy.insert(account.clone());
        let wants_more = rules.iter().any(|r| needs_body(r) || needs_cc(r));
        let missing: Vec<String> = if wants_more {
            let s = store.lock().ok();
            mails
                .iter()
                .filter(|m| m.size <= MAX_RULE_FETCH)
                .filter(|m| {
                    s.as_ref()
                        .is_some_and(|s| s.body(&m.id).ok().flatten().is_none())
                })
                .take(MAX_FETCH_PER_PASS)
                .map(|m| m.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        let handle = self.ready_handle(&account).filter(|_| !self.demo);
        let (Some(h), false) = (handle, missing.is_empty()) else {
            self.apply_rules(account, rules, junk, mails, run, cx);
            return;
        };
        let st = store.clone();
        let job = self.rt.spawn(async move {
            for id in missing {
                match mail::fetch_body(&h, &id).await {
                    Ok(b) => {
                        if let Ok(mut s) = st.lock() {
                            let _ = s.put_body(&b);
                        }
                    }
                    Err(e) => tracing::info!("rules: no body for a mail: {e:#}"),
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let _ = job.await;
            let _ = this.update(cx, |s, cx| {
                s.apply_rules(account, rules, junk, mails, run, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The matching itself runs off the UI thread, the notice and the server changes
    /// after it here. The account stays busy until then.
    fn apply_rules(
        &mut self,
        account: String,
        rules: Vec<Rule>,
        junk: bool,
        mails: Vec<MessageSummary>,
        run: Run,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_for(&account) else {
            self.rules_busy.remove(&account);
            return;
        };
        let me = self.own_addresses(&account);
        // only now: a sender can be chosen while the texts were fetched
        let junk = junk.then(|| self.junk_pass(&account, &store)).flatten();
        // the demo has no server, there a queue would wait for ever
        let queue = (!self.demo).then(|| account.clone());
        let job = self
            .rt
            .spawn_blocking(move || {
                let junk = junk.map(|j| j.taught(&store));
                rules_pass(queue.as_deref(), &store, &rules, junk.as_ref(), &mails, &me, run.marks())
            });
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let _ = this.update(cx, |s, cx| {
                s.rules_busy.remove(&account);
                match out {
                    Ok(out) => s.after_rules_pass(account, out, run, cx),
                    Err(e) => {
                        tracing::warn!("rules pass stopped: {e}");
                        s.notice = Some(tr!("The rules stopped half way, see the log").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn after_rules_pass(
        &mut self,
        account: String,
        out: PassOut,
        run: Run,
        cx: &mut Context<Self>,
    ) {
        if run != Run::Auto || out.hit > 0 {
            self.notice = Some(rules_notice(run, out.hit, out.later));
        }
        // the mail is gone from the inbox, so this one is told also after a rule
        if out.junk > 0 {
            self.notice = Some(crate::junk_filter::junk_notice(out.junk));
        }
        if out.changes.is_empty() && out.queued == 0 {
            return;
        }
        self.recount_other(&account);
        self.refresh_lists(cx);
        if out.queued > 0 {
            if !out.gone.is_empty() {
                self.tabs_forget(&account, &out.gone, cx);
                self.hits_leave(&account, &out.gone);
            }
            self.refresh_pending();
            self.ensure_pending_timer(cx);
            self.replay_pending(&account, cx);
        }
        if out.changes.is_empty() {
            return;
        }
        self.send_changes_for(account, RUNNING_RULES, out.changes, |_, _, _| {}, cx);
    }

    /// A Focused/Other or category change by hand on mails of an imap or pop account:
    /// the cache keeps it over the next sync.
    pub(crate) fn keep_local_choice(&mut self, on: &[crate::row_owner::Target]) {
        for t in on.iter().filter(|t| self.is_local_account(&t.account)) {
            let Some(store) = self.store_for(&t.account) else { continue };
            // a choice by hand: this is no new mail for the rules any more
            if let Ok(mut s) = store.lock()
                && let Err(e) = s.mark_local(std::slice::from_ref(&t.id), true, now())
            {
                tracing::warn!("local mark not kept: {e}");
            }
        }
    }

    /// "Always move to Focused/Other" for an imap or pop sender: kept in the settings,
    /// and the mails of the sender in the Inbox follow at once.
    pub(crate) fn always_focus_local(
        &mut self,
        address: &str,
        focused: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(addr) = lower_address(address) else {
            return;
        };
        let account = self.active_id.clone();
        let key = addr.clone();
        self.update_settings(
            move |st| {
                st.local_mail
                    .focus_senders
                    .entry(account)
                    .or_default()
                    .insert(key, focused);
            },
            cx,
        );
        let Some(inbox) = self.inbox_id.clone() else {
            return;
        };
        let ids: Vec<String> = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.messages(&inbox, store::MAX_LOCAL_PASS).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.from_address.eq_ignore_ascii_case(&addr) && m.focused != focused)
            .map(|m| m.id)
            .collect();
        if let Ok(mut s) = self.store.lock() {
            for id in &ids {
                let _ = s.set_focused(id, focused);
            }
        }
        let on: Vec<_> = ids.iter().map(|id| self.target_of(id)).collect();
        self.keep_local_choice(&on);
        self.notice = Some(tr!(
            "Mail from {addr} goes to {focused} from now on", addr = addr, focused = if focused { tr!("Focused") } else { trc!("inbox|Other") }));
        self.refresh_lists(cx);
    }
}

#[cfg(test)]
mod tests;
