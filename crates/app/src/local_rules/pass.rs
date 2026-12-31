// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One pass over new mail: which rule fits and what it changes.

use super::*;

/// Can the rules run on a mail in this pass?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ready {
    /// every fact the rules want is there
    All,
    /// too big to fetch: it runs without the rules that need the text or Cc
    WithoutText,
    /// the text is not here yet (offline, failed, past the cap): next pass again
    Later,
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

/// What one pass did, worked out off the UI thread.
#[derive(Default)]
pub(super) struct PassOut {
    /// not in the queue on disk, these go to the server from memory
    pub(super) changes: Vec<Change>,
    /// in the queue already
    pub(super) queued: usize,
    /// moved or deleted mails of the queued ones
    pub(super) gone: Vec<String>,
    pub(super) hit: usize,
    pub(super) later: usize,
    /// moved by the junk filter, not in `hit`
    pub(super) junk: usize,
}

impl Run {
    /// Mark the mails as done for the rules. Not after one rule or an other folder,
    /// a new mail must still get all rules from the auto pass then.
    pub(super) fn marks(self) -> bool {
        match self {
            Run::Auto => true,
            Run::ByHand { mark, .. } => mark,
        }
    }
}

/// "Name <a>; b" into its parts.
pub(super) fn people(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn lower_address(s: &str) -> Option<String> {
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

pub(super) fn ready(wants_text: bool, has_body: bool, size: u64) -> Ready {
    if !wants_text || has_body {
        Ready::All
    } else if size > MAX_RULE_FETCH {
        Ready::WithoutText
    } else {
        Ready::Later
    }
}

/// The rules that can decide without the text and Cc of a mail.
pub(super) fn without_text(rules: &[Rule]) -> Vec<Rule> {
    rules
        .iter()
        .filter(|r| !needs_body(r) && !needs_cc(r))
        .cloned()
        .collect()
}

/// The cache and the actions for one mail after its plan.
pub(super) fn plan_changes(s: &mut Store, m: &MessageSummary, p: &Plan) -> Vec<Change> {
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

/// The line in the bar after a pass. `later` mails wait for their text.
pub(super) fn rules_notice(run: Run, hit: usize, later: usize) -> String {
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
/// With `queue` (the account) the server ones go in the queue on disk under the same lock,
/// before the mail counts as done: closed half way they still go out the next time.
pub(super) fn rules_pass(
    queue: Option<&str>,
    store: &Mutex<Store>,
    rules: &[Rule],
    junk: Option<&JunkPass>,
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
        let mut p = use_rules.plan(&facts_of(&cur, body.as_ref()), me);
        // a rule that matched wins, that is what the user asked for
        let is_junk = p.matched.is_empty()
            && junk.is_some_and(|j| j.is_junk(&cur))
            && s.junk_by_filter(&cur, now()).is_ok();
        if is_junk {
            p.move_to = junk.map(|j| j.folder.clone());
        }
        if !p.does_something() {
            continue;
        }
        let c = plan_changes(&mut s, &cur, &p);
        if is_junk {
            out.junk += usize::from(!c.is_empty());
        } else {
            out.hit += usize::from(!c.is_empty());
        }
        for change in c {
            let kept = queue.is_some_and(|a| match s.pending_add(a, &change.id, &change.op) {
                Ok(_) => true,
                Err(e) => {
                    tracing::warn!("rules: a change is not in the queue, sent directly: {e}");
                    false
                }
            });
            if !kept {
                out.changes.push(change);
                continue;
            }
            out.queued += 1;
            if matches!(change.op, PendingOp::Move(_) | PendingOp::Delete { .. }) {
                out.gone.push(change.id);
            }
        }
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
