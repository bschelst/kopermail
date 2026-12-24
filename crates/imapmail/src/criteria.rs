// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The search box with operators as imap UID SEARCH keys (rfc 3501 6.4.4). Values go
//! as quoted strings with \ and " escaped and no line breaks, so a typed value can
//! never end the string and add own keys. Non ascii text asks for CHARSET UTF-8.

use outlook_core::search_query::{Day, Filter, Query, Term};

/// What the search asks the server: the folder (None = inbox) and the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Criteria {
    pub folder: Option<String>,
    pub keys: String,
}

/// a quoted imap string, safe for any typed text
pub(crate) fn quoted(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for c in v.chars().filter(|c| !c.is_control()) {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The key of one term, None when imap has no key for it (checked on the hits then).
fn key(t: &Term) -> Option<String> {
    let k = match &t.filter {
        Filter::Text(w) => format!("TEXT {}", quoted(w)),
        Filter::From(w) => format!("FROM {}", quoted(w)),
        Filter::To(w) => format!("TO {}", quoted(w)),
        Filter::Cc(w) => format!("CC {}", quoted(w)),
        Filter::Subject(w) => format!("SUBJECT {}", quoted(w)),
        Filter::Body(w) => format!("BODY {}", quoted(w)),
        // imap has no attachment key, a mixed mail is the usual sign of one
        Filter::HasAttachment => "HEADER Content-Type \"multipart/mixed\"".into(),
        Filter::Unread => "UNSEEN".into(),
        Filter::Read => "SEEN".into(),
        Filter::Flagged => "FLAGGED".into(),
        Filter::Before(d) => format!("BEFORE {}", d.imap()),
        Filter::After(d) => format!("SINCE {}", d.imap()),
        Filter::On(d) => format!("ON {}", d.imap()),
        Filter::Larger(n) => format!("LARGER {}", (*n).min(u64::from(u32::MAX))),
        Filter::Smaller(n) => format!("SMALLER {}", (*n).min(u64::from(u32::MAX))),
        // a category is a keyword (keywords.rs), always an atom so it goes as it is
        Filter::Category(c) => format!("KEYWORD {}", crate::keywords::keyword_of(c)?),
        // a folder is the mailbox we select, pins are ours
        Filter::In(_) | Filter::Pinned => return None,
    };
    Some(if t.negated { format!("NOT {k}") } else { k })
}

pub fn criteria(q: &Query) -> Criteria {
    let folder = q.terms.iter().find_map(|t| match &t.filter {
        Filter::In(name) if !t.negated => Some(name.clone()),
        _ => None,
    });
    let keys: Vec<String> = q.terms.iter().filter_map(key).collect();
    let mut keys = if keys.is_empty() {
        "ALL".to_owned()
    } else {
        keys.join(" ")
    };
    if !keys.is_ascii() {
        keys = format!("CHARSET UTF-8 {keys}");
    }
    Criteria { folder, keys }
}

/// today in the local zone, for today/yesterday
pub fn today() -> Day {
    use chrono::Datelike;
    let now = chrono::Local::now().date_naive();
    let month = u8::try_from(now.month()).unwrap_or(1);
    let day = u8::try_from(now.day()).unwrap_or(1);
    Day::new(now.year(), month, day).unwrap_or(Day {
        year: 2026,
        month: 1,
        day: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(text: &str) -> Criteria {
        criteria(&Query::parse(text, Day::new(2026, 12, 2).unwrap()))
    }

    #[test]
    fn keys() {
        assert_eq!(
            c("from:ana is:unread before:2026-11-03 size:>1k").keys,
            "FROM \"ana\" UNSEEN BEFORE 3-Nov-2026 LARGER 1024"
        );
        assert_eq!(c("to:x cc:y subject:z body:w").keys, "TO \"x\" CC \"y\" SUBJECT \"z\" BODY \"w\"");
        assert_eq!(c("is:read is:flagged on:today after:yesterday").keys,
            "SEEN FLAGGED ON 2-Dec-2026 SINCE 1-Dec-2026");
        assert_eq!(c("size:<2m").keys, "SMALLER 2097152");
    }

    #[test]
    fn negation_and_words() {
        assert_eq!(c("-is:read \"big deal\"").keys, "NOT SEEN TEXT \"big deal\"");
        assert_eq!(c("-from:bob").keys, "NOT FROM \"bob\"");
    }

    #[test]
    fn folder_and_local_terms() {
        let x = c("in:Archive is:pinned");
        assert_eq!(x.folder.as_deref(), Some("Archive"));
        assert_eq!(x.keys, "ALL");
        assert_eq!(c("-in:spam").folder, None);
    }

    #[test]
    fn injection_stays_in_the_string() {
        let k = c(r#"subject:a\" "#).keys;
        assert_eq!(k, r#"SUBJECT "a\\""#);
        // a line break can not start a new command
        let k = c("from:a\r\nX LOGOUT").keys;
        assert!(!k.contains('\r') && !k.contains('\n'));
        assert_eq!(quoted("x\"y\\z"), r#""x\"y\\z""#);
    }

    #[test]
    fn non_ascii_asks_utf8() {
        assert_eq!(c("from:josé").keys, "CHARSET UTF-8 FROM \"josé\"");
        assert!(!c("from:jose").keys.starts_with("CHARSET"));
    }

    #[test]
    fn category_is_a_keyword() {
        assert_eq!(c("category:red").keys, "KEYWORD red");
        assert_eq!(c("category:important").keys, "KEYWORD $label1");
        assert_eq!(c("-category:Work").keys, "NOT KEYWORD $label2");
        assert_eq!(c("category:privé").keys, "KEYWORD priv#C3#A9");
        // a name that can be no category: checked on the hits
        assert_eq!(c("category:a;b").keys, "ALL");
    }

    #[test]
    fn has_attachment() {
        assert_eq!(c("has:attachment").keys, "HEADER Content-Type \"multipart/mixed\"");
    }

    #[test]
    fn today_is_a_real_day() {
        assert!(today().year >= 2024);
    }
}
