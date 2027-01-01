// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A saved rule to a rule of the server and back, and the checks on it.

use lang::tr;
use super::*;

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
        return Err(tr!(
            "A size is between 1 and {max} KB", max = settings::MAX_RULE_KB));
    }
    if let (Some(over), Some(under)) = (r.size_over_kb, r.size_under_kb)
        && under <= over
    {
        return Err(tr!("Smaller than must be more than bigger than, else nothing matches").into());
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
        return Err(tr!("The rule needs a name").into());
    }
    if !mail::local_rules::has_condition(r) {
        return Err(tr!("The rule needs at least one condition").into());
    }
    check_local_fields(r)?;
    let acts = r.move_to.is_some()
        || r.delete
        || r.mark_read
        || r.flag
        || !r.categories.is_empty()
        || r.focus.is_some();
    if !acts {
        return Err(tr!("The rule needs at least one action").into());
    }
    if r.from
        .iter()
        .chain(&r.sent_to)
        .any(|a| mail::bare_address(a).is_none())
    {
        return Err(tr!("From and Sent to take mail addresses").into());
    }
    Ok(())
}
