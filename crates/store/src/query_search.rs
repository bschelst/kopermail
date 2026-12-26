// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The search box with operators (`from:ana is:unread before:2026-11-01`) on the cache.
//! Every term becomes a piece of WHERE with its values as parameters, never pasted in
//! the sql. Words use LIKE like the plain search: the body only matches for mails
//! whose body is in the cache (opened once), the preview counts for all.

use outlook_core::MessageSummary;
use outlook_core::search_query::{Day, Filter, Query, Term};
use rusqlite::types::Value;

use super::{MAX_PAGE, Result, SELECT, SEP, Store, like_escape, row_to_message};

/// The unix second a day starts, in the zone of the user. A function and not one offset:
/// a day in the other half of the year has an other one (summer time).
pub type DayStart<'a> = &'a dyn Fn(Day) -> i64;

/// cc and bcc part of bodies.recipients ("to \x1f cc \x1f bcc")
const CC_PART: &str = "substr(COALESCE(b.recipients, ''), instr(COALESCE(b.recipients, ''), char(31)) + 1)";

fn like(v: &str) -> Value {
    Value::Text(format!("%{}%", like_escape(v)))
}

/// Same pattern for `n` places in the sql.
fn likes(v: &str, n: usize) -> Vec<Value> {
    vec![like(v); n]
}

/// The sql of one filter (not yet turned around) and its values.
fn condition(f: &Filter, day_start: DayStart) -> (String, Vec<Value>) {
    const L: &str = "LIKE ? ESCAPE '\\'";
    match f {
        Filter::Text(w) => (
            format!(
                "(m.subject {L} OR m.sender {L} OR m.preview {L} OR m.from_address {L}
                  OR m.recipients {L} OR COALESCE(b.text, '') {L})"
            ),
            likes(w, 6),
        ),
        Filter::From(w) => (
            format!("(m.sender {L} OR m.from_address {L})"),
            likes(w, 2),
        ),
        Filter::To(w) => (format!("m.recipients {L}"), likes(w, 1)),
        Filter::Cc(w) => (format!("{CC_PART} {L}"), likes(w, 1)),
        Filter::Subject(w) => (format!("m.subject {L}"), likes(w, 1)),
        Filter::Body(w) => (
            format!("(m.preview {L} OR COALESCE(b.text, '') {L})"),
            likes(w, 2),
        ),
        Filter::HasAttachment => ("m.has_attachments = 1".into(), Vec::new()),
        Filter::Unread => ("m.is_read = 0".into(), Vec::new()),
        Filter::Read => ("m.is_read = 1".into(), Vec::new()),
        Filter::Flagged => ("m.flagged = 1".into(), Vec::new()),
        Filter::Pinned => ("COALESCE(l.pinned, 0) = 1".into(), Vec::new()),
        // folder name without wildcards (like = ascii case blind), or its id (inbox)
        Filter::In(name) => (
            format!("(COALESCE(f.name, '') {L} OR m.folder_id {L})"),
            vec![Value::Text(like_escape(name)); 2],
        ),
        // one whole category, they are kept as a\x1eb\x1ec
        Filter::Category(c) => (
            format!("(char(30) || m.categories || char(30)) {L}"),
            vec![Value::Text(format!(
                "%{SEP}{}{SEP}%",
                like_escape(&c.replace(SEP, ""))
            ))],
        ),
        Filter::Before(d) => (
            "m.received < ?".into(),
            vec![Value::Integer(day_start(*d))],
        ),
        Filter::After(d) => (
            "m.received >= ?".into(),
            vec![Value::Integer(day_start(*d))],
        ),
        Filter::On(d) => {
            let start = day_start(*d);
            // the start of the next day, a day can have 23 or 25 hours
            let end = d.plus_days(1).map_or(start + 86_400, day_start);
            (
                "(m.received >= ? AND m.received < ?)".into(),
                vec![Value::Integer(start), Value::Integer(end)],
            )
        }
        // a mail of unknown size (0) is in neither
        Filter::Larger(n) => (
            "(m.size > 0 AND m.size > ?)".into(),
            vec![Value::Integer(i64::try_from(*n).unwrap_or(i64::MAX))],
        ),
        Filter::Smaller(n) => (
            "(m.size > 0 AND m.size < ?)".into(),
            vec![Value::Integer(i64::try_from(*n).unwrap_or(i64::MAX))],
        ),
    }
}

fn term_sql(t: &Term, day_start: DayStart) -> (String, Vec<Value>) {
    let (sql, values) = condition(&t.filter, day_start);
    if t.negated {
        // the joined columns are COALESCEd, so NOT never meets a NULL
        (format!("NOT {sql}"), values)
    } else {
        (sql, values)
    }
}

fn needs_body(q: &Query) -> bool {
    q.terms.iter().any(|t| {
        matches!(
            t.filter,
            Filter::Text(_) | Filter::Body(_) | Filter::Cc(_)
        )
    })
}

impl Store {
    /// Search the cache with a parsed query, newest first. `offset` is a fixed zone in
    /// seconds east of utc, for the day bounds of before:/after:/on:.
    pub fn search_query(
        &self,
        q: &Query,
        offset: i64,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        self.search_query_in(q, &|d| d.start_unix(offset), None, limit)
    }

    /// The same, only in one folder when `folder` is given.
    pub fn search_query_in(
        &self,
        q: &Query,
        day_start: DayStart,
        folder: Option<&str>,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let mut joins = String::new();
        if needs_body(q) {
            joins.push_str(" LEFT JOIN bodies b ON b.id = m.id");
        }
        if q.terms.iter().any(|t| matches!(t.filter, Filter::In(_))) {
            joins.push_str(" LEFT JOIN folders f ON f.id = m.folder_id");
        }
        let (parts, values): (Vec<String>, Vec<Vec<Value>>) =
            q.terms.iter().map(|t| term_sql(t, day_start)).unzip();
        let mut parts = parts;
        let mut values: Vec<Value> = values.into_iter().flatten().collect();
        if let Some(f) = folder {
            parts.push("m.folder_id = ?".into());
            values.push(Value::Text(f.to_owned()));
        }
        values.push(Value::Integer(i64::from(limit.clamp(1, MAX_PAGE))));
        let sql = format!(
            "{SELECT}{joins} WHERE {} ORDER BY m.received DESC LIMIT ?",
            parts.join(" AND ")
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(values), row_to_message)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
#[path = "query_search_tests.rs"]
mod tests;
