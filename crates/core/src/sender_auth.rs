// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sender check as the receiving mail server wrote it down in the topmost
//! Authentication-Results header. Shared by the reader (Graph and imap) and the imap
//! sync, so the local rules know it too.

/// the check is not there or says nothing clear
pub const UNKNOWN: u8 = 0;
pub const PASSED: u8 = 1;
/// spf/dkim/dmarc failed: the From can be faked
pub const FAILED: u8 = 2;

/// longest reason text kept, a header is sender controlled in parts
const MAX_REASON: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Unknown,
    Passed,
    /// with the methods that said so, like "spf fail, dmarc fail"
    Failed(String),
}

impl Verdict {
    /// as kept in the cache
    pub fn code(&self) -> u8 {
        match self {
            Verdict::Unknown => UNKNOWN,
            Verdict::Passed => PASSED,
            Verdict::Failed(_) => FAILED,
        }
    }
}

/// Value of `name=` in an Authentication-Results header, lowercase.
fn method_result<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header
        .split(|c: char| c == ';' || c.is_whitespace())
        .filter_map(|part| part.split_once('='))
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
}

/// The verdict of one Authentication-Results value (the first one of the mail, the one
/// of the own server, lower ones can come from anywhere).
pub fn verdict(header_value: &str) -> Verdict {
    let value = header_value.to_ascii_lowercase();
    let result = |m| method_result(&value, m);
    let failed = |v: Option<&str>| matches!(v, Some("fail" | "softfail" | "permerror"));
    let (compauth, dmarc) = (result("compauth"), result("dmarc"));
    if failed(compauth) || (compauth.is_none() && failed(dmarc)) {
        let reason = ["spf", "dkim", "dmarc"]
            .iter()
            .filter_map(|m| result(m).map(|r| format!("{m} {r}")))
            .collect::<Vec<_>>()
            .join(", ");
        let reason: String = reason
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_REASON)
            .collect();
        return Verdict::Failed(reason);
    }
    if matches!(compauth, Some("pass" | "softpass"))
        || matches!(dmarc, Some("pass" | "bestguesspass"))
    {
        return Verdict::Passed;
    }
    Verdict::Unknown
}

/// What the own server wrote per check, for the "Verify sender" view.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Details {
    /// server that did the checks (the authserv-id), when it is named
    pub checked_by: Option<String>,
    /// ("SPF", "fail") and so on, in the order spf, dkim, dmarc, compauth
    pub checks: Vec<(&'static str, String)>,
    /// domain the mail was send from (smtp.mailfrom)
    pub mailed_by: Option<String>,
    /// domain that signed the mail (dkim header.d), only with a passed signature
    pub signed_by: Option<String>,
}

/// longest single value kept in the details
const MAX_VALUE: usize = 100;

/// Only the chars a domain, address or result word has: the header is partly sender
/// controlled. A odd char makes the whole value go: dropping it could make
/// exa\u{200b}mple.com look like example.com
fn clean(v: &str) -> Option<String> {
    let v = v.trim_matches(|c: char| c == '"' || c == '<' || c == '>' || c.is_whitespace());
    let ok = !v.is_empty()
        && v.len() <= MAX_VALUE
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@' | '+'));
    ok.then(|| v.to_ascii_lowercase())
}

/// Text without the (comments) of a header.
fn no_comments(s: &str) -> String {
    let mut depth = 0usize;
    s.chars()
        .filter(|&c| match c {
            '(' => {
                depth += 1;
                false
            }
            ')' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0,
        })
        .collect()
}

/// The details of one Authentication-Results value (the topmost one, like `verdict`).
pub fn details(header_value: &str) -> Details {
    const METHODS: [(&str, &str); 4] =
        [("spf", "SPF"), ("dkim", "DKIM"), ("dmarc", "DMARC"), ("compauth", "Composite")];
    let text = no_comments(header_value);
    let mut out = Details::default();
    for (i, clause) in text.split(';').take(50).enumerate() {
        let mut words = clause.split_whitespace();
        let Some(first) = words.next() else { continue };
        let Some((method, result)) = first.split_once('=') else {
            // microsoft leaves the server name out, others put it first
            if i == 0 {
                out.checked_by = clean(first);
            }
            continue;
        };
        let method = method.to_ascii_lowercase();
        let Some(&(_, label)) = METHODS.iter().find(|(m, _)| *m == method) else {
            continue;
        };
        if out.checks.iter().any(|(l, _)| *l == label) {
            continue;
        }
        let Some(result) = clean(result) else { continue };
        let passed = result == "pass";
        out.checks.push((label, result));
        for w in words {
            let Some((k, v)) = w.split_once('=') else { continue };
            match (method.as_str(), k.to_ascii_lowercase().as_str()) {
                ("spf", "smtp.mailfrom") if out.mailed_by.is_none() => {
                    // an address gives its domain, that is what spf checked
                    out.mailed_by = clean(v.rsplit('@').next().unwrap_or(v));
                }
                // only a good signature says who signed, a broken one says nothing
                ("dkim", "header.d") if passed && out.signed_by.is_none() => {
                    out.signed_by = clean(v)
                }
                _ => {}
            }
        }
    }
    let order = |l: &str| METHODS.iter().position(|(_, x)| *x == l).unwrap_or(9);
    out.checks.sort_by_key(|(l, _)| order(l));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_of_microsoft_and_others() {
        let ms = "spf=fail (sender IP is 1.2.3.4) smtp.mailfrom=alerts.example.com; \
                  dkim=none (message not signed) header.d=none;dmarc=fail action=none \
                  header.from=example.com;compauth=fail reason=001";
        let d = details(ms);
        assert_eq!(d.checked_by, None);
        assert_eq!(d.mailed_by.as_deref(), Some("alerts.example.com"));
        assert_eq!(d.signed_by, None);
        let labels: Vec<_> = d.checks.iter().map(|(l, r)| format!("{l} {r}")).collect();
        assert_eq!(labels, ["SPF fail", "DKIM none", "DMARC fail", "Composite fail"]);

        let other = "mx.example.org; dkim=pass header.d=Mail.Example.net; \
                     spf=pass smtp.mailfrom=bounce@send.example.net";
        let d = details(other);
        assert_eq!(d.checked_by.as_deref(), Some("mx.example.org"));
        assert_eq!(d.signed_by.as_deref(), Some("mail.example.net"));
        assert_eq!(d.mailed_by.as_deref(), Some("send.example.net"));
        assert_eq!(d.checks[0], ("SPF", "pass".to_string()));

        // control chars and junk stay out
        let d = details("spf=pass smtp.mailfrom=<x\u{202e}y.com>; dkim=fa\u{7}il");
        assert_eq!(d.checks, [("SPF", "pass".to_string())]);
        assert_eq!(d.mailed_by, None);
        assert_eq!(details("spf=pass smtp.mailfrom=exa\u{200b}mple.com").mailed_by, None);
        assert_eq!(details(""), Details::default());
    }

    #[test]
    fn the_three_outcomes() {
        assert_eq!(verdict("mx.example; spf=pass dmarc=pass").code(), PASSED);
        assert_eq!(
            verdict("mx.example; spf=fail; dmarc=fail"),
            Verdict::Failed("spf fail, dmarc fail".into())
        );
        assert_eq!(verdict("mx.example; spf=pass").code(), UNKNOWN);
        // compauth wins over dmarc
        assert_eq!(verdict("x; dmarc=fail compauth=pass").code(), PASSED);
    }
}
