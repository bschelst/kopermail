// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Rules and Focused/Other for imap, pop and gmail accounts. They run here, after a
//! sync, on the new mail of the Inbox, once per mail (the cache keeps a mark). The
//! actions go the normal way (cache first, then the server or the waiting queue).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use gpui::{Context, StatefulInteractiveElement as _};
use mail::local_rules::{Facts, Plan, RuleSet, needs_body, needs_cc};
use mail::mailbox::{Rule, SentMe};
use outlook_core::MessageSummary;
use settings::{LocalRule, RuleMe};
use store::{PendingOp, Place, Store};

use crate::pending::Change;
use crate::state::Shell;

/// a body is fetched for a rule only up to this size, a bigger mail uses its preview
const MAX_RULE_FETCH: u64 = 2 * 1024 * 1024;
/// bodies fetched for rules in one pass at most
const MAX_FETCH_PER_PASS: usize = 50;

fn me_to_mail(m: RuleMe) -> SentMe {
    match m {
        RuleMe::Any => SentMe::Any,
        RuleMe::To => SentMe::To,
        RuleMe::Cc => SentMe::Cc,
        RuleMe::ToOrCc => SentMe::ToOrCc,
        RuleMe::OnlyMe => SentMe::OnlyMe,
    }
}

fn me_to_settings(m: SentMe) -> RuleMe {
    match m {
        SentMe::Any => RuleMe::Any,
        SentMe::To => RuleMe::To,
        SentMe::Cc => RuleMe::Cc,
        SentMe::ToOrCc => RuleMe::ToOrCc,
        SentMe::OnlyMe => RuleMe::OnlyMe,
    }
}

/// A kept rule as the editor and the matching know it, `i` is its place in the list.
pub(crate) fn to_rule(r: &LocalRule, i: usize) -> Rule {
    Rule {
        id: r.id.clone(),
        name: r.name.clone(),
        enabled: r.enabled,
        sequence: u32::try_from(i + 1).unwrap_or(u32::MAX),
        from: r.from.clone(),
        sender_contains: r.sender_contains.clone(),
        subject_contains: r.subject_contains.clone(),
        body_contains: r.body_contains.clone(),
        sent_to: r.sent_to.clone(),
        recipient_contains: r.recipient_contains.clone(),
        me: me_to_mail(r.me),
        move_to: r.move_to.clone(),
        delete: r.delete,
        mark_read: r.mark_read,
        flag: r.flag,
        categories: r.categories.clone(),
        forward_to: Vec::new(),
        stop: r.stop,
        complex: false,
        focus: r.focus,
        size_over_kb: r.size_over_kb,
        size_under_kb: r.size_under_kb,
        regex: r.regex,
    }
}

pub(crate) fn from_rule(r: &Rule) -> LocalRule {
    LocalRule {
        id: r.id.clone(),
        name: r.name.trim().to_owned(),
        enabled: r.enabled,
        from: r.from.clone(),
        sender_contains: r.sender_contains.clone(),
        subject_contains: r.subject_contains.clone(),
        body_contains: r.body_contains.clone(),
        sent_to: r.sent_to.clone(),
        recipient_contains: r.recipient_contains.clone(),
        me: me_to_settings(r.me),
        move_to: r.move_to.clone(),
        delete: r.delete,
        mark_read: r.mark_read,
        flag: r.flag,
        categories: r.categories.clone(),
        focus: r.focus,
        stop: r.stop,
        size_over_kb: r.size_over_kb,
        size_under_kb: r.size_under_kb,
        regex: r.regex,
    }
}

/// The size and regex part of the check, the editor shows it under those fields.
pub(crate) fn check_local_fields(r: &Rule) -> Result<(), String> {
    let kb_ok = |n: Option<u32>| n.is_none_or(|n| (1..=settings::MAX_RULE_KB).contains(&n));
    if !kb_ok(r.size_over_kb) || !kb_ok(r.size_under_kb) {
        return Err(format!(
            "A size is between 1 and {} KB",
            settings::MAX_RULE_KB
        ));
    }
    if let (Some(over), Some(under)) = (r.size_over_kb, r.size_under_kb)
        && under <= over
    {
        return Err("Smaller than must be more than bigger than, else nothing matches".into());
    }
    if !r.regex {
        return Ok(());
    }
    let lists = [
        &r.sender_contains,
        &r.subject_contains,
        &r.body_contains,
        &r.recipient_contains,
    ];
    for (list, field) in lists.into_iter().zip(crate::mailbox_ui::CONTAINS_FIELDS) {
        for p in list {
            mail::local_rules::build_pattern(p)
                .map_err(|why| crate::mailbox_ui::pattern_error(field, &why))?;
        }
    }
    Ok(())
}

/// Can this rule be kept? The reason when not.
pub(crate) fn check_local(r: &Rule) -> Result<(), String> {
    if r.name.trim().is_empty() {
        return Err("The rule needs a name".into());
    }
    if !mail::local_rules::has_condition(r) {
        return Err("The rule needs at least one condition".into());
    }
    check_local_fields(r)?;
    let acts = r.move_to.is_some()
        || r.delete
        || r.mark_read
        || r.flag
        || !r.categories.is_empty()
        || r.focus.is_some();
    if !acts {
        return Err("The rule needs at least one action".into());
    }
    if r.from
        .iter()
        .chain(&r.sent_to)
        .any(|a| mail::bare_address(a).is_none())
    {
        return Err("From and Sent to take mail addresses".into());
    }
    Ok(())
}

/// "Name <a>; b" into its parts.
fn people(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

fn lower_address(s: &str) -> Option<String> {
    mail::bare_address(s).map(str::to_ascii_lowercase)
}

/// What a rule can see of a mail: the list row, and the cached body when there is one.
pub(crate) fn facts_of(m: &MessageSummary, body: Option<&outlook_core::MessageBody>) -> Facts {
    Facts {
        from: m.from.clone(),
        from_address: m.from_address.clone(),
        to: body.map_or_else(|| people(&m.to), |b| b.to.clone()),
        cc: body.map(|b| b.cc.clone()).unwrap_or_default(),
        subject: m.subject.clone(),
        // no body: no body words, the preview is not the whole text
        body: body.map(|b| b.text.clone()),
        sender_failed: m.sender_auth == outlook_core::sender_auth::FAILED,
        size: m.size,
    }
}

/// Can the rules run on a mail in this pass?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ready {
    /// every fact the rules want is there
    All,
    /// too big to fetch: it runs without the rules that need the text or Cc
    WithoutText,
    /// the text is not here yet (offline, failed, past the cap): next pass again
    Later,
}

fn ready(wants_text: bool, has_body: bool, size: u64) -> Ready {
    if !wants_text || has_body {
        Ready::All
    } else if size > MAX_RULE_FETCH {
        Ready::WithoutText
    } else {
        Ready::Later
    }
}

/// The rules that can decide without the text and Cc of a mail.
fn without_text(rules: &[Rule]) -> Vec<Rule> {
    rules
        .iter()
        .filter(|r| !needs_body(r) && !needs_cc(r))
        .cloned()
        .collect()
}

/// The cache and the actions for one mail after its plan.
fn plan_changes(s: &mut Store, m: &MessageSummary, p: &Plan) -> Vec<Change> {
    let mut out = Vec::new();
    let id = m.id.clone();
    if p.mark_read && !m.is_read && s.set_read(&id, true).is_ok() {
        out.push(Change::new(&id, PendingOp::Read(true)));
    }
    if p.flag && !m.flagged && s.set_flagged(&id, true).is_ok() {
        out.push(Change::new(&id, PendingOp::Flag(true)));
    }
    let mut cats = m.categories.clone();
    for c in &p.categories {
        if !cats.iter().any(|x| x.eq_ignore_ascii_case(c)) {
            cats.push(c.clone());
        }
    }
    if cats != m.categories && s.set_categories(&id, &cats).is_ok() {
        out.push(Change::new(&id, PendingOp::Categories(cats)));
    }
    if let Some(f) = p.focus.filter(|f| *f != m.focused)
        && s.set_focused(&id, f).is_ok()
    {
        out.push(Change::new(&id, PendingOp::Focused(f)));
    }
    // leaving the folder comes last, the other changes are about this copy
    let place = if p.delete {
        Some(PendingOp::Delete { permanent: false })
    } else {
        p.move_to
            .as_ref()
            .filter(|f| **f != m.folder_id)
            .map(|f| PendingOp::Move(Place::Folder(f.clone())))
    };
    if let Some(op) = place
        && s.remove_message(&id).is_ok()
    {
        out.push(Change::new(&id, op));
    }
    out
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// How a pass of the rules was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run {
    /// on new mail after a sync
    Auto,
    /// by hand on a folder; `capped` when only the newest mails were looked at.
    /// `mark`: all rules ran on the Inbox, the mails count as done for the auto pass
    ByHand { capped: bool, mark: bool },
}

impl Run {
    /// Mark the mails as done for the rules. Not after one rule or an other folder,
    /// a new mail must still get all rules from the auto pass then.
    fn marks(self) -> bool {
        match self {
            Run::Auto => true,
            Run::ByHand { mark, .. } => mark,
        }
    }
}

/// What one pass did, worked out off the UI thread.
#[derive(Default)]
struct PassOut {
    changes: Vec<Change>,
    hit: usize,
    later: usize,
}

/// The line in the bar after a pass. `later` mails wait for their text.
fn rules_notice(run: Run, hit: usize, later: usize) -> String {
    let main = match (run, hit) {
        (Run::Auto, 0) => "Rules: no mail matched".to_owned(),
        (Run::Auto, 1) => "Rules: 1 mail handled".to_owned(),
        (Run::Auto, n) => format!("Rules: {n} mails handled"),
        // by hand an other text, the bar does not show the same line twice
        (Run::ByHand { .. }, 0) => "Run rules: no mail matched".to_owned(),
        (Run::ByHand { .. }, 1) => "Run rules: applied to 1 mail".to_owned(),
        (Run::ByHand { .. }, n) => format!("Run rules: applied to {n} mails"),
    };
    let main = match later {
        0 => main,
        1 => format!("{main}, 1 waits for its text"),
        n => format!("{main}, {n} wait for their text"),
    };
    if matches!(run, Run::ByHand { capped: true, .. }) {
        format!("{main} (only the newest {} looked at)", store::MAX_LIST)
    } else {
        main
    }
}

/// The rules on the mails, the cache changes made here, the server ones returned.
/// One lock per mail so the list keeps working in the mean time.
fn rules_pass(
    store: &Mutex<Store>,
    rules: &[Rule],
    mails: &[MessageSummary],
    me: &[String],
    mark: bool,
) -> PassOut {
    let wants_text = rules.iter().any(|r| needs_body(r) || needs_cc(r));
    // patterns are built here once, not per mail
    let all = RuleSet::new(rules);
    let short = RuleSet::new(&without_text(rules));
    let mut out = PassOut::default();
    let mut done = Vec::new();
    for m in mails {
        let Ok(mut s) = store.lock() else {
            break;
        };
        // gone in the mean time (moved by hand): nothing to do
        let Some(cur) = s.message(&m.id).ok().flatten() else {
            done.push(m.id.clone());
            continue;
        };
        let body = s.body(&cur.id).ok().flatten();
        let use_rules = match ready(wants_text, body.is_some(), cur.size) {
            Ready::All => &all,
            Ready::WithoutText => &short,
            Ready::Later => {
                out.later += 1;
                continue;
            }
        };
        done.push(cur.id.clone());
        let p = use_rules.plan(&facts_of(&cur, body.as_ref()), me);
        if !p.does_something() {
            continue;
        }
        let c = plan_changes(&mut s, &cur, &p);
        out.hit += usize::from(!c.is_empty());
        out.changes.extend(c);
    }
    if !mark {
        return out;
    }
    match store.lock() {
        Ok(mut s) => {
            if let Err(e) = s.mark_local(&done, true, now()) {
                tracing::warn!("rule marks not kept: {e}");
            }
        }
        Err(_) => tracing::warn!("rule marks not kept: the cache is locked up"),
    }
    out
}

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
                s.unruled_in(&inbox, since, store::MAX_LOCAL_PASS).ok()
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
    fn known_people(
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
        if rules.is_empty() {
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
            self.apply_rules(account, rules, mails, run, cx);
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
                s.apply_rules(account, rules, mails, run, cx);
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
        mails: Vec<MessageSummary>,
        run: Run,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_for(&account) else {
            self.rules_busy.remove(&account);
            return;
        };
        let me = self.own_addresses(&account);
        let job = self
            .rt
            .spawn_blocking(move || rules_pass(&store, &rules, &mails, &me, run.marks()));
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let _ = this.update(cx, |s, cx| {
                s.rules_busy.remove(&account);
                match out {
                    Ok(out) => s.after_rules_pass(account, out, run, cx),
                    Err(e) => {
                        tracing::warn!("rules pass stopped: {e}");
                        s.notice = Some("The rules stopped half way, see the log".into());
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
        if out.changes.is_empty() {
            return;
        }
        self.refresh_lists(cx);
        self.send_changes_for(account, "Running rules", out.changes, |_, _, _| {}, cx);
    }

    /// A Focused/Other or category change by hand on mails of an imap or pop account:
    /// the cache keeps it over the next sync.
    pub(crate) fn keep_local_choice(&mut self, ids: &[String]) {
        if !self.is_local_account(&self.active_id) || ids.is_empty() {
            return;
        }
        // a choice by hand: this is no new mail for the rules any more
        if let Ok(mut s) = self.store.lock()
            && let Err(e) = s.mark_local(ids, true, now())
        {
            tracing::warn!("local mark not kept: {e}");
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
        self.keep_local_choice(&ids);
        self.notice = Some(format!(
            "Mail from {addr} goes to {} from now on",
            if focused { "Focused" } else { "Other" }
        ));
        self.refresh_lists(cx);
    }
}

impl Shell {
    /// Change the kept rules of the open account, then the page shows them again.
    pub(crate) fn change_local_rules(
        &mut self,
        change: impl FnOnce(&mut Vec<LocalRule>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let account = self.active_id.clone();
        self.update_settings(
            move |st| change(st.local_mail.rules.entry(account).or_default()),
            cx,
        );
        self.reload_rules(cx);
    }

    /// The rule of the editor into the settings: a new one at the end.
    pub(crate) fn save_local_rule(&mut self, rule: Rule, cx: &mut Context<Self>) {
        if let Err(why) = check_local(&rule) {
            self.notice = Some(why.into());
            return;
        }
        let mut kept = from_rule(&rule);
        if kept.id.is_empty() {
            kept.id = format!("r{:x}", chrono::Utc::now().timestamp_micros());
        }
        let full =
            self.settings.local_mail.rules_of(&self.active_id).len() >= settings::MAX_LOCAL_RULES;
        if full && rule.id.is_empty() {
            self.notice = Some("That is the most rules one account can have".into());
            return;
        }
        self.change_local_rules(
            move |list| match list.iter_mut().find(|r| r.id == kept.id) {
                Some(r) => *r = kept,
                None => list.push(kept),
            },
            cx,
        );
        if let Some(f) = self.forms.rules.as_mut() {
            f.edit = None;
        }
        self.notice = Some("Rule saved, it runs on new mail in the Inbox".into());
    }

    /// One place up in the order the rules run.
    pub(crate) fn move_local_rule_up(&mut self, id: String, cx: &mut Context<Self>) {
        self.change_local_rules(
            move |list| {
                if let Some(i) = list.iter().position(|r| r.id == id)
                    && i > 0
                {
                    list.swap(i, i - 1);
                }
            },
            cx,
        );
    }

    /// Settings > Mail: Focused and Other on or off per imap or pop account.
    pub(crate) fn local_focus_rows(
        &self,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Stateful<gpui::Div>> {
        if !self.settings.mail.focused_inbox {
            return Vec::new();
        }
        let ids: Vec<(String, String)> = self
            .settings
            .accounts
            .iter()
            .filter(|a| self.is_local_account(&a.id))
            .map(|a| (a.id.clone(), a.address.clone()))
            .collect();
        ids.into_iter()
            .enumerate()
            .map(|(i, (id, address))| {
                let on = self.settings.local_mail.focus_on(&id);
                let label = format!("Focused Inbox for {address}");
                crate::ui::toggle_row(
                    ("local-focus", i),
                    &label,
                    // the why once, under the first one
                    (i == 0).then_some("Decided on this computer: lists, newsletters and no-reply senders go to Other, people you know stay in Focused"),
                    on,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.update_settings(
                        move |st| {
                            let off = &mut st.local_mail.focus_off;
                            if on {
                                off.push(id);
                            } else {
                                off.retain(|a| *a != id);
                            }
                        },
                        cx,
                    );
                    this.reload_from_store();
                }))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_goes_there_and_back() {
        let r = LocalRule {
            id: "r1".into(),
            name: "News".into(),
            enabled: true,
            from: vec!["a@b.example".into()],
            me: RuleMe::OnlyMe,
            focus: Some(false),
            categories: vec!["Shops".into()],
            stop: true,
            ..LocalRule::default()
        };
        let m = to_rule(&r, 2);
        assert_eq!(m.sequence, 3);
        assert_eq!(m.me, SentMe::OnlyMe);
        assert_eq!(from_rule(&m), r);
    }

    #[test]
    fn what_a_local_rule_needs() {
        let ok = Rule {
            name: "x".into(),
            subject_contains: vec!["a".into()],
            focus: Some(true),
            ..Rule::default()
        };
        assert!(check_local(&ok).is_ok());
        assert!(
            check_local(&Rule {
                name: " ".into(),
                ..ok.clone()
            })
            .is_err()
        );
        assert!(
            check_local(&Rule {
                focus: None,
                ..ok.clone()
            })
            .is_err()
        );
        assert!(
            check_local(&Rule {
                subject_contains: vec![],
                ..ok.clone()
            })
            .is_err()
        );
        assert!(
            check_local(&Rule {
                from: vec!["nope".into()],
                ..ok.clone()
            })
            .is_err()
        );
        // size alone is a condition, a range that can never match is not
        let size = Rule {
            subject_contains: vec![],
            size_over_kb: Some(100),
            ..ok.clone()
        };
        assert!(check_local(&size).is_ok());
        assert!(
            check_local(&Rule {
                size_under_kb: Some(100),
                ..size.clone()
            })
            .is_err()
        );
        assert!(
            check_local(&Rule {
                size_under_kb: Some(500),
                ..size.clone()
            })
            .is_ok()
        );
        assert!(
            check_local(&Rule {
                size_over_kb: Some(0),
                ..size
            })
            .is_err()
        );
        // a bad pattern is refused with the reason
        let bad = Rule {
            regex: true,
            subject_contains: vec!["(open".into()],
            ..ok.clone()
        };
        assert!(check_local(&bad).is_err_and(|why| why.starts_with("Subject contains: ")));
        assert!(
            check_local(&Rule {
                subject_contains: vec!["^in(voice|vite)$".into()],
                ..bad
            })
            .is_ok()
        );
        // round trip keeps the new fields
        let r = from_rule(&Rule {
            size_over_kb: Some(7),
            regex: true,
            ..ok
        });
        assert_eq!((r.size_over_kb, r.regex), (Some(7), true));
        assert_eq!(to_rule(&r, 0).size_over_kb, Some(7));
    }

    #[test]
    fn facts_from_the_row_and_the_body() {
        let m = MessageSummary {
            from: "Ann".into(),
            from_address: "ann@example.com".into(),
            to: "Bob <bob@example.com>; carl@example.com".into(),
            subject: "Hi".into(),
            preview: "start".into(),
            ..MessageSummary::default()
        };
        let f = facts_of(
            &MessageSummary {
                size: 2048,
                ..m.clone()
            },
            None,
        );
        assert_eq!(f.size, 2048);
        let f = facts_of(&m, None);
        assert_eq!(f.to, ["Bob <bob@example.com>", "carl@example.com"]);
        assert_eq!(f.body, None, "the preview is no body");
        assert!(!f.sender_failed);
        let b = outlook_core::MessageBody {
            id: "1".into(),
            to: vec!["bob@example.com".into()],
            cc: vec!["me@example.com".into()],
            bcc: vec![],
            from: String::new(),
            text: "whole text".into(),
            html: None,
        };
        let f = facts_of(&m, Some(&b));
        assert_eq!(f.cc, ["me@example.com"]);
        assert_eq!(f.body.as_deref(), Some("whole text"));
    }

    #[test]
    fn no_decision_on_missing_facts() {
        // no rule wants the text: always
        assert_eq!(ready(false, false, 10), Ready::All);
        assert_eq!(ready(true, true, 10), Ready::All);
        // wanted and small enough to fetch: wait for it
        assert_eq!(ready(true, false, 10), Ready::Later);
        assert_eq!(ready(true, false, MAX_RULE_FETCH), Ready::Later);
        // too big: without the rules that want it
        assert_eq!(ready(true, false, MAX_RULE_FETCH + 1), Ready::WithoutText);
        let body = Rule {
            name: "b".into(),
            enabled: true,
            body_contains: vec!["x".into()],
            ..Rule::default()
        };
        let only = Rule {
            name: "o".into(),
            enabled: true,
            me: SentMe::OnlyMe,
            ..Rule::default()
        };
        let subject = Rule {
            name: "s".into(),
            enabled: true,
            subject_contains: vec!["x".into()],
            ..Rule::default()
        };
        let left = without_text(&[body, only, subject]);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "s");
    }

    #[test]
    fn the_bar_says_what_waits() {
        assert_eq!(rules_notice(Run::Auto, 2, 0), "Rules: 2 mails handled");
        let hand = Run::ByHand {
            capped: false,
            mark: false,
        };
        assert_eq!(
            rules_notice(hand, 0, 3),
            "Run rules: no mail matched, 3 wait for their text"
        );
        assert_eq!(rules_notice(hand, 12, 0), "Run rules: applied to 12 mails");
        assert_eq!(
            rules_notice(
                Run::ByHand {
                    capped: true,
                    mark: true
                },
                1,
                0
            ),
            "Run rules: applied to 1 mail (only the newest 5000 looked at)"
        );
    }

    #[test]
    fn only_a_full_run_marks_mail_done() {
        assert!(Run::Auto.marks());
        assert!(
            Run::ByHand {
                capped: false,
                mark: true
            }
            .marks()
        );
        assert!(
            !Run::ByHand {
                capped: true,
                mark: false
            }
            .marks()
        );
        let mut s = Store::open_in_memory().unwrap();
        let m = MessageSummary {
            id: "1".into(),
            folder_id: "inbox".into(),
            subject: "Weekly deals".into(),
            received: 10,
            ..MessageSummary::default()
        };
        s.upsert_messages(std::slice::from_ref(&m)).unwrap();
        s.mark_local(&["1".to_owned()], false, now()).unwrap();
        let store = Mutex::new(s);
        let one = vec![Rule {
            id: "a".into(),
            name: "a".into(),
            enabled: true,
            subject_contains: vec!["deals".into()],
            flag: true,
            ..Rule::default()
        }];
        let unruled = |st: &Mutex<Store>| st.lock().unwrap().unruled_in("inbox", 0, 50).unwrap();
        // one rule by hand: the other rules still have to run on it
        let out = rules_pass(&store, &one, std::slice::from_ref(&m), &[], false);
        assert_eq!(out.hit, 1);
        assert_eq!(unruled(&store).len(), 1);
        rules_pass(&store, &one, std::slice::from_ref(&m), &[], true);
        assert!(unruled(&store).is_empty());
    }

    #[test]
    fn the_plan_goes_into_the_cache() {
        let mut s = Store::open_in_memory().unwrap();
        let m = MessageSummary {
            id: "1".into(),
            folder_id: "inbox".into(),
            focused: true,
            categories: vec!["Red".into()],
            ..MessageSummary::default()
        };
        s.upsert_messages(std::slice::from_ref(&m)).unwrap();
        let p = Plan {
            mark_read: true,
            flag: true,
            categories: vec!["red".into(), "Shops".into()],
            focus: Some(false),
            move_to: Some("f.News".into()),
            ..Plan::default()
        };
        let c = plan_changes(&mut s, &m, &p);
        let ops: Vec<_> = c.iter().map(|c| c.op.clone()).collect();
        assert_eq!(
            ops,
            [
                PendingOp::Read(true),
                PendingOp::Flag(true),
                PendingOp::Categories(vec!["Red".into(), "Shops".into()]),
                PendingOp::Focused(false),
                PendingOp::Move(Place::Folder("f.News".into())),
            ]
        );
        assert!(
            s.message("1").unwrap().is_none(),
            "moved out of the cache folder"
        );
    }
}
