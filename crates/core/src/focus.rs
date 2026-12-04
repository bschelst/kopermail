// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Focused or Other for accounts whose server has no such thing (imap, pop, gmail).
//! Decided on this computer from a few headers and the people you know, nothing leaves it.

/// Why a mail looks like bulk mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bulk {
    /// List-Unsubscribe or List-Id
    ListHeader,
    /// Precedence: bulk, list or junk
    Precedence,
    /// Auto-Submitted with anything but "no"
    AutoSubmitted,
    /// noreply@, mailer-daemon@, newsletter@ and the like
    NoReplySender,
    /// a domain or subdomain that only sends mass mail
    BulkSender,
}

/// the part before the @ of senders nobody answers to
const NO_REPLY_LOCAL: [&str; 14] = [
    "noreply",
    "no-reply",
    "no_reply",
    "donotreply",
    "do-not-reply",
    "do_not_reply",
    "mailer-daemon",
    "postmaster",
    "notifications",
    "notification",
    "newsletter",
    "newsletters",
    "news",
    "marketing",
];

/// the start of a local part that says the same ("noreply-billing@", "bounce+123@")
const NO_REPLY_PREFIX: [&str; 4] = ["noreply", "no-reply", "donotreply", "bounce"];

/// subdomains mass mailers send from (news.shop.com, email.shop.com)
const BULK_SUBDOMAINS: [&str; 8] = [
    "news.",
    "newsletter.",
    "email.",
    "e.",
    "mail.notifications.",
    "mailing.",
    "marketing.",
    "info.",
];

/// domains of mass mail services, the sender is never one person
const BULK_DOMAINS: [&str; 12] = [
    "mailchimp.com",
    "mcsv.net",
    "mcdlv.net",
    "sendgrid.net",
    "amazonses.com",
    "mailgun.org",
    "sparkpostmail.com",
    "mandrillapp.com",
    "constantcontact.com",
    "cmail19.com",
    "cmail20.com",
    "list-manage.com",
];

/// header values longer than this are not looked at more
const MAX_VALUE: usize = 200;

fn first_word(v: &str) -> String {
    v.trim()
        .chars()
        .take(MAX_VALUE)
        .collect::<String>()
        .split(|c: char| c.is_whitespace() || c == ';' || c == '(')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Is the sender address one of the "nobody reads answers" kind, or a mass mailer?
pub fn sender_signal(address: &str) -> Option<Bulk> {
    let a = address.trim().to_ascii_lowercase();
    let (local, domain) = a.rsplit_once('@')?;
    if local.is_empty() || domain.is_empty() {
        return None;
    }
    let local_base = local.split('+').next().unwrap_or(local);
    if NO_REPLY_LOCAL.contains(&local_base)
        || NO_REPLY_PREFIX.iter().any(|p| local_base.starts_with(p))
    {
        return Some(Bulk::NoReplySender);
    }
    let bulk_domain = BULK_DOMAINS
        .iter()
        .any(|d| domain == *d || domain.ends_with(&format!(".{d}")));
    // a subdomain only counts with a real domain after it (news.shop.com, not news.com)
    let bulk_sub = BULK_SUBDOMAINS.iter().any(|s| {
        domain
            .strip_prefix(s)
            .is_some_and(|rest| rest.contains('.'))
    });
    (bulk_domain || bulk_sub).then_some(Bulk::BulkSender)
}

/// The first bulk sign of a mail. `header` gives the raw value of a header by name
/// (None when it is not there), `from` the bare sender address.
pub fn bulk_signal(header: impl Fn(&str) -> Option<String>, from: &str) -> Option<Bulk> {
    let has = |n: &str| header(n).is_some_and(|v| !v.trim().is_empty());
    if has("List-Unsubscribe") || has("List-Id") {
        return Some(Bulk::ListHeader);
    }
    if let Some(p) = header("Precedence")
        && matches!(first_word(&p).as_str(), "bulk" | "list" | "junk")
    {
        return Some(Bulk::Precedence);
    }
    if let Some(a) = header("Auto-Submitted") {
        let w = first_word(&a);
        if !w.is_empty() && w != "no" {
            return Some(Bulk::AutoSubmitted);
        }
    }
    sender_signal(from)
}

/// Focused (true) or Other. The own choice for the sender always wins, then someone you
/// know is Focused, then the bulk signs say Other, the rest is Focused.
pub fn decide(sender_choice: Option<bool>, known_person: bool, bulk: bool) -> bool {
    match sender_choice {
        Some(focused) => focused,
        None => known_person || !bulk,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers<'a>(list: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |n| {
            list.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn each_header_sign() {
        let person = "ann@example.com";
        assert_eq!(bulk_signal(headers(&[]), person), None);
        assert_eq!(
            bulk_signal(headers(&[("List-Unsubscribe", "<mailto:x@y.z>")]), person),
            Some(Bulk::ListHeader)
        );
        assert_eq!(
            bulk_signal(headers(&[("List-Id", "<team.lists.example.com>")]), person),
            Some(Bulk::ListHeader)
        );
        // an empty header is no sign
        assert_eq!(bulk_signal(headers(&[("List-Id", "  ")]), person), None);
        for p in ["bulk", "List", "junk (spam)"] {
            let h = [("Precedence", p)];
            assert_eq!(
                bulk_signal(headers(&h), person),
                Some(Bulk::Precedence),
                "{p}"
            );
        }
        assert_eq!(
            bulk_signal(headers(&[("Precedence", "first-class")]), person),
            None
        );
        assert_eq!(
            bulk_signal(headers(&[("Auto-Submitted", "auto-generated")]), person),
            Some(Bulk::AutoSubmitted)
        );
        assert_eq!(
            bulk_signal(
                headers(&[("Auto-Submitted", "auto-replied; owner-email=a@b.c")]),
                person
            ),
            Some(Bulk::AutoSubmitted)
        );
        assert_eq!(
            bulk_signal(headers(&[("Auto-Submitted", "No")]), person),
            None
        );
    }

    #[test]
    fn senders() {
        for a in [
            "noreply@shop.com",
            "No-Reply@Shop.com",
            "donotreply@bank.example",
            "MAILER-DAEMON@mx.example.com",
            "notifications@github.com",
            "newsletter@paper.example",
            "noreply-billing@cloud.example",
            "bounce+abc123@lists.example.org",
            "news+week@shop.example",
        ] {
            assert_eq!(sender_signal(a), Some(Bulk::NoReplySender), "{a}");
        }
        for a in [
            "deals@news.shop.com",
            "hi@email.store.example",
            "x@bounce.mailchimp.com",
            "y@sendgrid.net",
        ] {
            assert_eq!(sender_signal(a), Some(Bulk::BulkSender), "{a}");
        }
        for a in [
            "ann@example.com",
            "bob@news.com",
            "newsroom@paper.example",
            "",
            "nope",
        ] {
            assert_eq!(sender_signal(a), None, "{a}");
        }
    }

    #[test]
    fn the_order_of_the_choice() {
        // own choice wins over all
        assert!(!decide(Some(false), true, false));
        assert!(decide(Some(true), false, true));
        // someone I know wins over bulk headers
        assert!(decide(None, true, true));
        // bulk is Other
        assert!(!decide(None, false, true));
        // the rest Focused
        assert!(decide(None, false, false));
    }
}
