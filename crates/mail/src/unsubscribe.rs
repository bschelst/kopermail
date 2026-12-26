// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Unsubscribe from a mailing list in one click: the List-Unsubscribe header (RFC 2369)
//! and List-Unsubscribe-Post (RFC 8058). Only reading the headers and the mail for a
//! mailto: here, the web request is made by the app.

use crate::mime_out::{
    base64_lines, clean_line, crlf, encode_word, mailbox, message_id, valid_address,
};

/// longest link kept, a longer one is no unsubscribe link
const MAX_URL: usize = 2048;
/// entries looked at, a header with more is junk
const MAX_ENTRIES: usize = 8;
const MAX_SUBJECT: usize = 200;
/// the question before it goes out shows all of this. More was sent then what was shown
pub const MAX_BODY: usize = 300;
/// the whole header, more is cut before it is read
const MAX_HEADER: usize = 8000;

/// A mailto: of the header: where to and what to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mailto {
    pub to: String,
    pub subject: Option<String>,
    pub body: Option<String>,
}

/// What the headers of one mail offer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Unsubscribe {
    /// the first https link
    pub https: Option<String>,
    /// the first plain http link, only ever opened in the browser
    pub http: Option<String>,
    pub mailto: Option<Mailto>,
    /// List-Unsubscribe-Post: List-Unsubscribe=One-Click is there
    pub one_click: bool,
}

/// How to unsubscribe, best way first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// RFC 8058: a POST to this https link, nothing else needed
    Post(String),
    /// a mail to the list
    Mail(Mailto),
    /// the page of the list, the user does the rest there
    Browser(String),
}

impl Unsubscribe {
    pub fn action(&self) -> Option<Action> {
        if self.one_click
            && let Some(u) = &self.https
        {
            return Some(Action::Post(u.clone()));
        }
        if let Some(m) = &self.mailto {
            return Some(Action::Mail(m.clone()));
        }
        self.https
            .clone()
            .or_else(|| self.http.clone())
            .map(Action::Browser)
    }

    /// Who is asked to stop, for the question: the mail address or the host of the link.
    pub fn target(&self) -> String {
        match self.action() {
            Some(Action::Mail(m)) => m.to,
            Some(Action::Post(u) | Action::Browser(u)) => {
                host_of(&u).unwrap_or_default().to_owned()
            }
            None => String::new(),
        }
    }
}

impl Mailto {
    /// The subject that goes out, the list can leave it out.
    pub fn subject_text(&self) -> String {
        clean_line(
            self.subject.as_deref().unwrap_or("unsubscribe"),
            MAX_SUBJECT,
        )
    }

    /// The text that goes out.
    pub fn body_text(&self) -> String {
        self.body.clone().unwrap_or_else(|| "unsubscribe".into())
    }

    /// the domain the mail goes to, lowercase
    pub fn domain(&self) -> String {
        self.to
            .rsplit_once('@')
            .map(|(_, d)| d.to_ascii_lowercase())
            .unwrap_or_default()
    }
}

/// second level names under a country code, like co.uk or com.au: the name before them
/// is the one that counts. No full public suffix list here, this covers the usual ones.
const SECOND_LEVEL: [&str; 9] = ["co", "com", "net", "org", "ac", "gov", "edu", "ne", "or"];

/// The part of a host name one owner has: "news.shop.example" gives "shop.example",
/// "mail.shop.co.uk" gives "shop.co.uk". Lowercase, without a dot at the end.
pub fn registrable_domain(host: &str) -> String {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').filter(|l| !l.is_empty()).collect();
    let n = labels.len();
    let keep = if n >= 3 && labels[n - 1].len() == 2 && SECOND_LEVEL.contains(&labels[n - 2]) {
        3
    } else {
        2
    };
    labels[n.saturating_sub(keep)..].join(".")
}

/// Do the two hosts (or mail domains) belong to the same owner? Empty is never same.
pub fn same_owner(a: &str, b: &str) -> bool {
    let (a, b) = (registrable_domain(a), registrable_domain(b));
    !a.is_empty() && a == b
}

/// Read the two headers. None when there is nothing usable in them.
pub fn parse(list: &str, post: Option<&str>) -> Option<Unsubscribe> {
    let list = unfold(list);
    let mut out = Unsubscribe::default();
    for raw in entries(&list).take(MAX_ENTRIES) {
        // white space inside the brackets does not count (RFC 2369)
        let entry: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        if entry.len() > MAX_URL || entry.chars().any(|c| c.is_control()) {
            continue;
        }
        let lower = entry.to_ascii_lowercase();
        if lower.starts_with("https://") {
            if out.https.is_none() && host_of(&entry).is_some() {
                out.https = Some(entry);
            }
        } else if lower.starts_with("http://") {
            if out.http.is_none() && host_of(&entry).is_some() {
                out.http = Some(entry);
            }
        } else if lower.starts_with("mailto:") && out.mailto.is_none() {
            out.mailto = parse_mailto(&entry);
        }
    }
    out.one_click = post.is_some_and(|p| {
        unfold(p)
            .trim()
            .eq_ignore_ascii_case("List-Unsubscribe=One-Click")
    });
    (out.https.is_some() || out.http.is_some() || out.mailto.is_some()).then_some(out)
}

/// folded lines back to one, and not endless
fn unfold(s: &str) -> String {
    s.chars()
        .take(MAX_HEADER)
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// the parts between < and >, text outside them is a comment
fn entries(s: &str) -> impl Iterator<Item = &str> {
    s.split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>').map(|(inner, _)| inner.trim()))
}

/// The host of a http(s) link, None for a link without one or with a user:password@.
pub fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let host = if authority.starts_with('[') {
        authority.split_once(']').map(|(h, _)| &h[1..])?
    } else {
        authority.rsplit_once(':').map_or(authority, |(h, _)| h)
    };
    let ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    ok.then_some(host)
}

/// %XX back to bytes, as utf-8 (a broken one is replaced)
pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// RFC 6068 mailto: one address (the first), and subject and body when given.
fn parse_mailto(entry: &str) -> Option<Mailto> {
    let rest = &entry["mailto:".len()..];
    let (addr, query) = rest.split_once('?').unwrap_or((rest, ""));
    let to = percent_decode(addr.split(',').next().unwrap_or_default());
    if !valid_address(&to) {
        return None;
    }
    let mut m = Mailto {
        to,
        subject: None,
        body: None,
    };
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let v = percent_decode(v);
        if k.eq_ignore_ascii_case("subject") {
            m.subject = Some(clean_line(&v, MAX_SUBJECT)).filter(|s| !s.is_empty());
        } else if k.eq_ignore_ascii_case("body") {
            let body: String = v
                .chars()
                .filter(|c| !c.is_control() || *c == '\n' || *c == '\r')
                .take(MAX_BODY)
                .collect();
            m.body = Some(body).filter(|b| !b.trim().is_empty());
        }
    }
    Some(m)
}

/// The mail for a mailto: unsubscribe, from the account that got the newsletter.
pub fn mailto_mime(from_name: &str, from_address: &str, m: &Mailto) -> anyhow::Result<Vec<u8>> {
    if !valid_address(from_address) || !valid_address(&m.to) {
        anyhow::bail!("the address can not be used");
    }
    let subject = m.subject_text();
    let body = m.body_text();
    let head = format!(
        "From: {}\r\nTo: <{}>\r\nSubject: {}\r\nDate: {}\r\nMessage-ID: {}\r\n\
         MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n",
        mailbox(from_name, from_address),
        m.to,
        encode_word(&subject),
        crate::mime_out::now().to_rfc2822(),
        message_id(from_address),
    );
    Ok([
        head.into_bytes(),
        base64_lines(crlf(&body).as_bytes()).into_bytes(),
    ]
    .concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_click_with_both() {
        let u = parse(
            "<mailto:leave@news.example.com?subject=stop>,\r\n <https://news.example.com/u?id=1>",
            Some("List-Unsubscribe=One-Click"),
        )
        .unwrap();
        assert_eq!(u.https.as_deref(), Some("https://news.example.com/u?id=1"));
        assert_eq!(
            u.action(),
            Some(Action::Post("https://news.example.com/u?id=1".into()))
        );
        assert_eq!(u.target(), "news.example.com");
    }

    #[test]
    fn mailto_comes_before_a_page() {
        let u = parse(
            "<https://x.example/u>, <mailto:a@x.example?subject=Uit%20schrijven&body=bye>",
            None,
        )
        .unwrap();
        let Some(Action::Mail(m)) = u.action() else {
            panic!("a mail")
        };
        assert_eq!(m.to, "a@x.example");
        assert_eq!(m.subject.as_deref(), Some("Uit schrijven"));
        assert_eq!(m.body.as_deref(), Some("bye"));
        assert_eq!(u.target(), "a@x.example");
    }

    #[test]
    fn http_never_posts() {
        let u = parse("<http://x.example/u>", Some("List-Unsubscribe=One-Click")).unwrap();
        assert_eq!(
            u.action(),
            Some(Action::Browser("http://x.example/u".into()))
        );
        assert!(u.https.is_none());
    }

    #[test]
    fn folded_and_spaced_links() {
        let u = parse(
            "<https://x.example/\r\n\tlong/path>",
            Some(" List-Unsubscribe=One-Click\r\n"),
        )
        .unwrap();
        assert_eq!(u.https.as_deref(), Some("https://x.example/long/path"));
        assert!(u.one_click);
    }

    #[test]
    fn junk_gives_nothing() {
        assert!(parse("", None).is_none());
        assert!(parse("just text", None).is_none());
        assert!(parse("<javascript:alert(1)>, <ftp://x.example>", None).is_none());
        assert!(parse("<https://user:pw@x.example/u>", None).is_none());
        assert!(parse(&format!("<https://x.example/{}>", "a".repeat(3000)), None).is_none());
        assert!(parse("<mailto:not an address>", None).is_none());
        // the subject can not add a header
        let u = parse(
            "<mailto:a@x.example?subject=hi%0D%0ABcc:%20b@y.example>",
            None,
        )
        .unwrap();
        assert_eq!(
            u.mailto.unwrap().subject.as_deref(),
            Some("hi  Bcc: b@y.example")
        );
        // an unclosed bracket and broken percent codes do not panic
        assert!(parse("<https://x.example", None).is_none());
        assert!(parse("<mailto:a@x.example?subject=%E2%8>", None).is_some());
        // a post header alone or another value is no one click
        let u = parse("<https://x.example/u>", Some("List-Unsubscribe=Yes")).unwrap();
        assert!(!u.one_click);
    }

    #[test]
    fn who_owns_a_domain() {
        assert_eq!(registrable_domain("news.Shop.example."), "shop.example");
        assert_eq!(registrable_domain("mail.shop.co.uk"), "shop.co.uk");
        assert_eq!(registrable_domain("shop.example"), "shop.example");
        assert_eq!(registrable_domain("localhost"), "localhost");
        assert_eq!(registrable_domain(""), "");
        assert!(same_owner("lists.shop.example", "shop.example"));
        assert!(!same_owner("shop.example", "evil.example"));
        assert!(!same_owner("a.co.uk", "b.co.uk"));
        assert!(!same_owner("", ""));
        let m = Mailto {
            to: "Leave@Lists.Shop.example".into(),
            subject: None,
            body: Some("stop it".into()),
        };
        assert_eq!(m.domain(), "lists.shop.example");
        assert_eq!(m.subject_text(), "unsubscribe");
        assert_eq!(m.body_text(), "stop it");
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://a.example:8443/x"), Some("a.example"));
        assert_eq!(host_of("https://[::1]/x"), Some("::1"));
        assert_eq!(host_of("https://a b/"), None);
        assert_eq!(host_of("nothing"), None);
    }

    #[test]
    fn mail_for_mailto() {
        let m = Mailto {
            to: "leave@x.example".into(),
            subject: None,
            body: None,
        };
        let raw = String::from_utf8(mailto_mime("Ann", "ann@me.example", &m).unwrap()).unwrap();
        assert!(raw.contains("To: <leave@x.example>\r\n"));
        assert!(raw.contains("Subject: unsubscribe\r\n"));
        assert!(raw.contains("From: \"Ann\" <ann@me.example>\r\n"));
        assert!(mailto_mime("Ann", "bad", &m).is_err());
    }
}
