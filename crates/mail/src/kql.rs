// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The search box with operators on the server. Outlook gets KQL in $search for what
//! KQL knows (from, to, cc, subject, body, attachments, dates, size). Read, flagged,
//! pinned, category and folder are checked here on the hits, because $search does
//! not go together with $filter on messages. Only when nothing is left for KQL (just
//! `is:unread`) a $filter asks the server for the flags.
//! An imap account gets the typed text as is, the imap side builds its own SEARCH.

use anyhow::{Result, bail};
use outlook_core::MessageSummary;
use outlook_core::search_query::{Filter, Query, Term};

use crate::api::MailApi;
use crate::sync::{API, SUMMARY_FIELDS, encode_segment};

/// longest $search we send, a typed text is not longer than this anyway
const MAX_KQL: usize = 2000;

/// a value for inside the quoted $search: no quote, no backslash, no control chars,
/// in its own (escaped) quotes so AND/OR/NOT and spaces are just text
fn value(v: &str) -> String {
    let clean: String = v
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    format!("\\\"{}\\\"", clean.trim())
}

/// The KQL clause of a term, None when KQL can not do it (checked on the hits then).
fn clause(t: &Term) -> Option<String> {
    let c = match &t.filter {
        Filter::Text(w) => value(w),
        Filter::From(w) => format!("from:{}", value(w)),
        Filter::To(w) => format!("to:{}", value(w)),
        Filter::Cc(w) => format!("cc:{}", value(w)),
        Filter::Subject(w) => format!("subject:{}", value(w)),
        Filter::Body(w) => format!("body:{}", value(w)),
        Filter::HasAttachment => "hasattachment:true".into(),
        Filter::Before(d) => format!("received<{}", d.iso()),
        Filter::After(d) => format!("received>={}", d.iso()),
        Filter::On(d) => format!("received:{}", d.iso()),
        Filter::Larger(n) => format!("size>{n}"),
        Filter::Smaller(n) => format!("size<{n}"),
        Filter::Unread
        | Filter::Read
        | Filter::Flagged
        | Filter::Pinned
        | Filter::In(_)
        | Filter::Category(_) => return None,
    };
    Some(if t.negated { format!("NOT {c}") } else { c })
}

/// The KQL for $search, without the outer quotes. Empty when KQL has nothing to do.
pub fn kql(q: &Query) -> String {
    let all: Vec<String> = q.terms.iter().filter_map(clause).collect();
    let mut out = all.join(" AND ");
    if out.len() > MAX_KQL {
        // cut at a clause, never in the middle of one
        let mut keep = Vec::new();
        let mut len = 0;
        for c in all {
            len += c.len() + 5;
            if len > MAX_KQL {
                break;
            }
            keep.push(c);
        }
        out = keep.join(" AND ");
    }
    out
}

/// An odata $filter for the flags, for a query KQL has nothing for. Empty when none.
pub fn flag_filter(q: &Query) -> String {
    q.terms
        .iter()
        .filter_map(|t| {
            let (on, off) = match t.filter {
                Filter::Unread => ("IsRead eq false", "IsRead eq true"),
                Filter::Read => ("IsRead eq true", "IsRead eq false"),
                Filter::Flagged => ("Flag/FlagStatus eq 'Flagged'", "Flag/FlagStatus ne 'Flagged'"),
                _ => return None,
            };
            Some(if t.negated { off } else { on })
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// Does a server hit pass the terms KQL could not ask? `folder` gives the name of a
/// folder id, `pinned` the local pin of a mail.
pub fn keeps(
    m: &MessageSummary,
    q: &Query,
    folder: &dyn Fn(&str) -> Option<String>,
    pinned: &dyn Fn(&str) -> bool,
) -> bool {
    q.terms.iter().all(|t| {
        let hit = match &t.filter {
            Filter::Unread => !m.is_read,
            Filter::Read => m.is_read,
            Filter::Flagged => m.flagged,
            Filter::Pinned => m.pinned || pinned(&m.id),
            Filter::Category(c) => m.categories.iter().any(|x| x.eq_ignore_ascii_case(c)),
            Filter::In(name) => {
                m.folder_id.eq_ignore_ascii_case(name)
                    || folder(&m.folder_id).is_some_and(|f| f.eq_ignore_ascii_case(name))
            }
            // KQL did these already
            _ => return true,
        };
        hit != t.negated
    })
}

/// The path of the server search for a query with operators. The folder only counts
/// for outlook, a mail server searches like it always did.
pub fn search_path(text: &str, q: &Query, imap: bool, top: u32, folder: Option<&str>) -> Result<String> {
    let top = top.clamp(1, store::MAX_PAGE);
    if imap {
        let raw: String = text.chars().filter(|c| !c.is_control()).take(1000).collect();
        return Ok(format!("{API}/messages?x-query={}&$top={top}", encode_segment(&raw)));
    }
    let base = crate::folders::messages_base(folder);
    let kql = kql(q);
    if !kql.is_empty() {
        return Ok(format!(
            "{base}/messages?$search={}&$top={top}&$select={SUMMARY_FIELDS}",
            encode_segment(&format!("\"{kql}\""))
        ));
    }
    let filter = flag_filter(q);
    if filter.is_empty() {
        bail!("nothing in this search the server can look for, the local hits stay");
    }
    Ok(format!(
        "{base}/messages?$filter={}&$top={top}&$select={SUMMARY_FIELDS}",
        encode_segment(&filter)
    ))
}

/// The server search with operators, newest first, the not-KQL terms checked on the hits.
pub async fn search(
    api: &impl MailApi,
    text: &str,
    q: &Query,
    imap: bool,
    top: u32,
    folder: Option<&str>,
) -> Result<Vec<MessageSummary>> {
    let path = search_path(text, q, imap, top, folder)?;
    let mut hits = crate::folders::search_path(api, &path).await?;
    hits.sort_by_key(|m| std::cmp::Reverse(m.received));
    Ok(hits)
}

#[cfg(test)]
#[path = "kql_tests.rs"]
mod tests;
