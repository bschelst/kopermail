// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Saved search folders that run on the cache: one template, over all cached folders.
//! Only what the cache has can be found (a mail never synced is not there).

use outlook_core::MessageSummary;
use rusqlite::types::Value;

use super::{MAX_LIST, Result, SELECT, Store, StoreError, VISIBLE, like_escape, row_to_message};

/// addresses or words in one filter
const MAX_TERMS: usize = 10;
const MAX_TERM_LEN: usize = 254;

/// What a local search folder looks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalFilter {
    Unread,
    Flagged,
    UnreadOrFlagged,
    Important,
    /// sender is one of these addresses
    From(Vec<String>),
    /// my address is in To
    ToMe(String),
    Categorized,
    /// bigger than this many bytes (a mail of unknown size is left out)
    LargerThan(u64),
    /// received before this unix second
    OlderThan(i64),
    Attachments,
    /// any of the words in the subject or the preview
    Words(Vec<String>),
}

fn terms(list: &[String]) -> Result<Vec<String>> {
    let out: Vec<String> = list
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .take(MAX_TERMS)
        .map(str::to_owned)
        .collect();
    if out.is_empty() {
        return Err(StoreError::Invalid(
            "the search folder has nothing to search for",
        ));
    }
    if out.iter().any(|t| t.chars().count() > MAX_TERM_LEN) {
        return Err(StoreError::Invalid("a search term is too long"));
    }
    Ok(out)
}

/// The where part and its values. Values always go as parameters, never in the text.
fn condition(filter: &LocalFilter) -> Result<(String, Vec<Value>)> {
    Ok(match filter {
        LocalFilter::Unread => ("m.is_read = 0".into(), Vec::new()),
        LocalFilter::Flagged => ("m.flagged = 1".into(), Vec::new()),
        LocalFilter::UnreadOrFlagged => ("(m.is_read = 0 OR m.flagged = 1)".into(), Vec::new()),
        LocalFilter::Important => ("m.high_importance = 1".into(), Vec::new()),
        LocalFilter::Attachments => ("m.has_attachments = 1".into(), Vec::new()),
        LocalFilter::Categorized => ("m.categories <> ''".into(), Vec::new()),
        LocalFilter::LargerThan(bytes) => (
            "m.size > ?".into(),
            vec![Value::Integer((*bytes).min(i64::MAX as u64) as i64)],
        ),
        LocalFilter::OlderThan(cutoff) => ("m.received < ?".into(), vec![Value::Integer(*cutoff)]),
        LocalFilter::From(list) => {
            let list = terms(list)?;
            let marks = vec!["lower(m.from_address) = ?"; list.len()].join(" OR ");
            (
                format!("({marks})"),
                list.into_iter()
                    .map(|a| Value::Text(a.to_lowercase()))
                    .collect(),
            )
        }
        LocalFilter::ToMe(me) => {
            let me = terms(std::slice::from_ref(me))?.remove(0);
            // To is kept as "Name <address>; ...", so the address with its brackets
            (
                "lower(m.recipients) LIKE ? ESCAPE '\\'".into(),
                vec![Value::Text(format!(
                    "%<{}>%",
                    like_escape(&me.to_lowercase())
                ))],
            )
        }
        LocalFilter::Words(list) => {
            let list = terms(list)?;
            let one = "(m.subject LIKE ? ESCAPE '\\' OR m.preview LIKE ? ESCAPE '\\')";
            let sql = vec![one; list.len()].join(" OR ");
            let values = list
                .iter()
                .flat_map(|w| {
                    let p = Value::Text(format!("%{}%", like_escape(w)));
                    [p.clone(), p]
                })
                .collect();
            (format!("({sql})"), values)
        }
    })
}

impl Store {
    /// The mails of a local search folder over all cached folders, newest first. Drafts
    /// stay out, snoozed ones too until their time.
    pub fn filtered(&self, filter: &LocalFilter, limit: u32) -> Result<Vec<MessageSummary>> {
        let (cond, mut values) = condition(filter)?;
        values.push(Value::Integer(i64::from(limit.clamp(1, MAX_LIST))));
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE {cond} AND m.is_draft = 0 AND {VISIBLE}
             ORDER BY m.received DESC LIMIT ?"
        ))?;
        let rows = st.query_map(rusqlite::params_from_iter(values), row_to_message)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(s: &mut Store, f: impl Fn(&mut MessageSummary)) -> String {
        let n = s.stats().unwrap().messages;
        let mut m = MessageSummary {
            id: format!("m{n}"),
            folder_id: "inbox".into(),
            subject: "hello".into(),
            from: "Someone".into(),
            from_address: "someone@x.com".into(),
            preview: "nothing".into(),
            received: 1000 + n as i64,
            is_read: true,
            ..Default::default()
        };
        f(&mut m);
        s.upsert_messages(std::slice::from_ref(&m)).unwrap();
        m.id
    }

    fn ids(s: &Store, f: LocalFilter) -> Vec<String> {
        let mut out: Vec<String> = s
            .filtered(&f, 100)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        out.sort();
        out
    }

    #[test]
    fn each_template_finds_its_mails() {
        let mut s = Store::open_in_memory().unwrap();
        let plain = add(&mut s, |_| {});
        let unread = add(&mut s, |m| m.is_read = false);
        let flagged = add(&mut s, |m| m.flagged = true);
        let high = add(&mut s, |m| m.high_importance = true);
        let ann = add(&mut s, |m| m.from_address = "Ann@Example.com".into());
        let to_me = add(&mut s, |m| m.to = "Me <me@x.com>; Bob <bob@x.com>".into());
        let cat = add(&mut s, |m| m.categories = vec!["Red".into()]);
        let big = add(&mut s, |m| m.size = 500_000);
        let attach = add(&mut s, |m| m.has_attachments = true);
        let words = add(&mut s, |m| m.preview = "the 100% budget".into());
        let _draft = add(&mut s, |m| {
            m.is_draft = true;
            m.is_read = false;
        });
        assert_eq!(ids(&s, LocalFilter::Unread), vec![unread.clone()]);
        assert_eq!(ids(&s, LocalFilter::Flagged), vec![flagged.clone()]);
        let mut both = vec![unread, flagged];
        both.sort();
        assert_eq!(ids(&s, LocalFilter::UnreadOrFlagged), both);
        assert_eq!(ids(&s, LocalFilter::Important), vec![high]);
        assert_eq!(
            ids(&s, LocalFilter::From(vec!["ann@example.com".into()])),
            vec![ann]
        );
        assert_eq!(ids(&s, LocalFilter::ToMe("ME@x.com".into())), vec![to_me]);
        assert_eq!(ids(&s, LocalFilter::Categorized), vec![cat]);
        assert_eq!(ids(&s, LocalFilter::LargerThan(100 * 1024)), vec![big]);
        assert_eq!(ids(&s, LocalFilter::Attachments), vec![attach]);
        assert_eq!(ids(&s, LocalFilter::OlderThan(1001)), vec![plain]);
        // the % is plain text, not a wildcard
        assert_eq!(
            ids(&s, LocalFilter::Words(vec!["100%".into(), "nope".into()])),
            vec![words]
        );
        assert!(ids(&s, LocalFilter::Words(vec!["0% b_".into()])).is_empty());
    }

    #[test]
    fn empty_terms_are_refused() {
        let s = Store::open_in_memory().unwrap();
        assert!(
            s.filtered(&LocalFilter::From(vec![" ".into()]), 10)
                .is_err()
        );
        assert!(s.filtered(&LocalFilter::Words(Vec::new()), 10).is_err());
        assert!(s.filtered(&LocalFilter::ToMe(String::new()), 10).is_err());
        assert!(
            s.filtered(&LocalFilter::Words(vec!["x".repeat(300)]), 10)
                .is_err()
        );
    }

    #[test]
    fn quotes_in_terms_are_just_text() {
        let mut s = Store::open_in_memory().unwrap();
        let q = add(&mut s, |m| m.subject = "it's done".into());
        assert_eq!(ids(&s, LocalFilter::Words(vec!["it's".into()])), vec![q]);
        assert!(ids(&s, LocalFilter::From(vec!["x' OR 1=1 --".into()])).is_empty());
    }
}
