// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The $filter of a message list: only unread, from one sender, before or since a time.
//! A filter we do not know gives an error and never the whole folder: what comes back
//! here gets moved or deleted by Sweep and Block sender.

use serde_json::Value;

use crate::criteria::quoted;

/// Every part that is set must fit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub unread: bool,
    /// the bare address, lower case
    pub from: Option<String>,
    /// strictly before this time (unix seconds)
    pub before: Option<i64>,
    /// at or after this time (unix seconds)
    pub since: Option<i64>,
}

/// 'o''neil@x.com' -> o'neil@x.com
fn literal(v: &str) -> Option<String> {
    let inner = v.strip_prefix('\'')?.strip_suffix('\'')?;
    // a single quote that is not doubled ends the literal, what comes after is no value
    if inner.replace("''", "").contains('\'') {
        return None;
    }
    Some(inner.replace("''", "'"))
}

fn time(v: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(v).ok().map(|t| t.timestamp())
}

impl ListFilter {
    /// None for a filter we can not do.
    pub fn parse(text: &str) -> Option<Self> {
        let mut out = Self::default();
        for part in text.split(" and ") {
            let mut words = part.trim().splitn(3, ' ');
            let (field, op, value) = (words.next()?, words.next()?, words.next()?.trim());
            // a part that comes twice would drop the first one
            let new = match (field.to_ascii_lowercase().as_str(), op.to_ascii_lowercase().as_str()) {
                ("isread", "eq") if value.eq_ignore_ascii_case("false") => {
                    !std::mem::replace(&mut out.unread, true)
                }
                ("from/emailaddress/address", "eq") => {
                    let a = literal(value)?.trim().to_lowercase();
                    if a.is_empty() || a.chars().any(char::is_control) {
                        return None;
                    }
                    out.from.replace(a).is_none()
                }
                ("receiveddatetime", "lt") => out.before.replace(time(value)?).is_none(),
                ("receiveddatetime", "ge") => out.since.replace(time(value)?).is_none(),
                _ => return None,
            };
            if !new {
                return None;
            }
        }
        Some(out)
    }

    /// The UID SEARCH keys. A bit too wide on purpose (FROM is a part of the text, dates
    /// are whole days in an unknown time zone), `matches` decides.
    pub fn keys(&self) -> String {
        let mut keys = Vec::new();
        if self.unread {
            keys.push("UNSEEN".to_owned());
        }
        if let Some(a) = &self.from {
            keys.push(format!("FROM {}", quoted(a)));
        }
        // a mail without a Date header goes by the day it came in
        if let Some(d) = self.before.and_then(|t| day(t, 2)) {
            keys.push(format!("OR SENTBEFORE {d} BEFORE {d}"));
        }
        if let Some(d) = self.since.and_then(|t| day(t, -1)) {
            keys.push(format!("OR SENTSINCE {d} SINCE {d}"));
        }
        let keys = if keys.is_empty() { "ALL".to_owned() } else { keys.join(" ") };
        if keys.is_ascii() { keys } else { format!("CHARSET UTF-8 {keys}") }
    }

    /// Does this mail of a list answer really fit. A field that is not there does not.
    pub fn matches(&self, m: &Value) -> bool {
        let at = received(m);
        (!self.unread || m.get("IsRead").and_then(Value::as_bool) == Some(false))
            && self.from.as_ref().is_none_or(|want| {
                m.pointer("/From/EmailAddress/Address")
                    .and_then(Value::as_str)
                    .is_some_and(|a| a.trim().to_lowercase() == *want)
            })
            && self.before.is_none_or(|t| at.is_some_and(|at| at < t))
            && self.since.is_none_or(|t| at.is_some_and(|at| at >= t))
    }
}

/// When a mail of a list answer came in.
pub fn received(m: &Value) -> Option<i64> {
    m.get("ReceivedDateTime").and_then(Value::as_str).and_then(time)
}

/// The imap date of a time, `add` days further.
fn day(ts: i64, add: i64) -> Option<String> {
    let t = chrono::DateTime::from_timestamp(ts.checked_add(add * 86_400)?, 0)?;
    Some(t.format("%-d-%b-%Y").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mail(from: &str, read: bool, at: &str) -> Value {
        json!({"From": {"EmailAddress": {"Address": from}}, "IsRead": read, "ReceivedDateTime": at})
    }

    #[test]
    fn the_sender_filter_takes_only_that_sender() {
        let f = ListFilter::parse("From/EmailAddress/Address eq 'o''Neil@x.com'").unwrap();
        assert_eq!(f.from.as_deref(), Some("o'neil@x.com"));
        assert_eq!(f.keys(), "FROM \"o'neil@x.com\"");
        let at = "2026-12-01T10:00:00Z";
        assert!(f.matches(&mail("O'Neil@X.com", true, at)));
        // the server finds these too, it looks for a part of the text
        assert!(!f.matches(&mail("bo'neil@x.com", true, at)));
        assert!(!f.matches(&mail("o'neil@x.com.org", true, at)));
        assert!(!f.matches(&mail("", true, at)));
        assert!(!f.matches(&json!({})));
    }

    #[test]
    fn unread_and_times() {
        let f = ListFilter::parse("IsRead eq false").unwrap();
        assert_eq!(f.keys(), "UNSEEN");
        assert!(f.matches(&mail("a@x.com", false, "")));
        assert!(!f.matches(&mail("a@x.com", true, "")));
        assert!(!f.matches(&json!({})));

        let f = ListFilter::parse(
            "ReceivedDateTime lt 2026-12-10T12:00:00Z and ReceivedDateTime ge 2026-12-01T00:00:00Z",
        )
        .unwrap();
        assert_eq!(
            f.keys(),
            "OR SENTBEFORE 12-Dec-2026 BEFORE 12-Dec-2026 OR SENTSINCE 30-Nov-2026 SINCE 30-Nov-2026"
        );
        assert!(f.matches(&mail("a@x.com", true, "2026-12-01T00:00:00Z")));
        assert!(f.matches(&mail("a@x.com", true, "2026-12-10T11:59:59Z")));
        assert!(!f.matches(&mail("a@x.com", true, "2026-12-10T12:00:00Z")));
        assert!(!f.matches(&mail("a@x.com", true, "2026-11-30T23:59:59Z")));
    }

    #[test]
    fn a_filter_we_do_not_know_is_refused() {
        for bad in [
            "",
            "IsRead eq true",
            "IsRead ne false",
            "HasAttachments eq true",
            "From/EmailAddress/Address eq ''",
            "From/EmailAddress/Address eq x@y.com",
            "From/EmailAddress/Address eq 'a@b.c' or IsRead eq false",
            "From/EmailAddress/Address eq 'a@b.c' and From/EmailAddress/Address eq 'd@e.f'",
            "IsRead eq false and Size gt 5",
            "ReceivedDateTime lt yesterday",
        ] {
            assert_eq!(ListFilter::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_typed_address_can_not_add_search_keys() {
        let f = ListFilter { from: Some("a\" ALL \"b@x.com".into()), ..Default::default() };
        assert_eq!(f.keys(), "FROM \"a\\\" ALL \\\"b@x.com\"");
        let f = ListFilter { from: Some("josé@x.com".into()), ..Default::default() };
        assert!(f.keys().starts_with("CHARSET UTF-8 "));
    }
}
