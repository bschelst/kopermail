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

#[cfg(test)]
mod tests {
    use super::*;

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
