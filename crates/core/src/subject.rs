// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The marks that mail programs put in front of a subject: RE:, FW:, and what they are
//! called in the languages of the app. One list for everything that looks at them.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Reply,
    Forward,
    /// VS is a reply in Finnish and a forward in Norwegian and Danish, so it is not sure which one
    Unsure,
}

/// lower case, without the colon
const MARKS: [(&str, Mark); 28] = [
    ("re", Mark::Reply),
    ("aw", Mark::Reply),
    ("antw", Mark::Reply),
    ("sv", Mark::Reply),
    ("odp", Mark::Reply),
    ("r", Mark::Reply),
    ("res", Mark::Reply),
    ("回复", Mark::Reply),
    ("答复", Mark::Reply),
    ("回覆", Mark::Reply),
    ("返信", Mark::Reply),
    ("ynt", Mark::Reply),
    ("fw", Mark::Forward),
    ("fwd", Mark::Forward),
    ("wg", Mark::Forward),
    ("tr", Mark::Forward),
    ("doorst", Mark::Forward),
    ("pd", Mark::Forward),
    ("i", Mark::Forward),
    ("rv", Mark::Forward),
    ("enc", Mark::Forward),
    ("转发", Mark::Forward),
    ("轉寄", Mark::Forward),
    ("転送", Mark::Forward),
    ("vb", Mark::Forward),
    ("ilt", Mark::Forward),
    // the turkish I has a dot, the ascii compare does not know it
    ("İlt", Mark::Forward),
    ("vs", Mark::Unsure),
];

/// These are also a normal word or letter ("Res: 12 rooms", "ilt" is oxygen in danish). They count only in capitals
/// with a space after the colon, outlook writes them so.
const STRICT: [&str; 5] = ["r", "i", "res", "pd", "ilt"];

/// no mark is longer, with "[12]" and a space before the colon in it
const MAX_HEAD: usize = 14;

/// The mark in front of `s` and what comes after it.
fn first_mark(s: &str) -> Option<(Mark, &str)> {
    let (at, colon) = s.char_indices().take(MAX_HEAD).find(|(_, c)| matches!(c, ':' | '：'))?;
    let rest = &s[at + colon.len_utf8()..];
    let head = s[..at].trim();
    // "RE[2]" counts too
    let word = match head.strip_suffix(']').and_then(|h| h.split_once('[')) {
        Some((w, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => w.trim_end(),
        _ => head,
    };
    let (name, mark) = MARKS.iter().find(|(name, _)| name.eq_ignore_ascii_case(word))?;
    let sure = !STRICT.contains(name)
        || (word.chars().all(|c| c.is_ascii_uppercase())
            && (rest.is_empty() || rest.starts_with(char::is_whitespace)));
    sure.then(|| (*mark, rest.trim_start()))
}

/// The subject without the marks in front, case kept: "RE: Odp: FW: Plan" is "Plan".
pub fn without_marks(subject: &str) -> &str {
    let mut s = subject.trim();
    while let Some((_, rest)) = first_mark(s) {
        s = rest;
    }
    s
}

/// A forwarded mail by its subject.
pub fn is_forward(subject: &str) -> bool {
    matches!(first_mark(subject.trim()), Some((Mark::Forward, _)))
}

/// The subject of a reply: "RE: " in front, in stead of the "Odp: " or "AW: " that was
/// there. "RE: x" stays how it is, "FW: x" answered is "RE: FW: x", outlook does the same.
pub fn for_reply(subject: &str) -> String {
    with_one(subject, Mark::Reply, "RE: ", &["re"])
}

/// The subject of a forward, in the same way with "FW: ".
pub fn for_forward(subject: &str) -> String {
    with_one(subject, Mark::Forward, "FW: ", &["fw", "fwd"])
}

fn with_one(subject: &str, mark: Mark, prefix: &str, own: &[&str]) -> String {
    let subject = subject.trim();
    let mut rest = subject;
    let mut count = 0;
    while let Some((_, after)) = first_mark(rest).filter(|(m, _)| *m == mark) {
        rest = after;
        count += 1;
    }
    let is_own = subject
        .split_once(':')
        .is_some_and(|(head, _)| own.iter().any(|o| o.eq_ignore_ascii_case(head)));
    if count == 1 && is_own {
        subject.to_owned()
    } else {
        format!("{prefix}{rest}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_of_all_languages_go_off() {
        for s in [
            "Plan", "RE: Plan", "Odp: Plan", "ODP: PD: Plan", "R: I: Plan", "RE: Odp: RE: R: Plan",
            "Fwd:Plan", "Re[2]: Antw: Plan", "RE : TR : Plan", "RES: ENC: Plan", "RV: Plan",
            "SV: VS: Plan", "Doorst: Plan", "AW: WG: Plan", "回复：Plan", "回覆: Plan", "答复: 转发: Plan",
            "SV: VB: Plan", "YNT: İLT: Plan", "Ynt: İlt: Plan", "返信: 転送: Plan", "  fwd:  Plan ",
        ] {
            assert_eq!(without_marks(s), "Plan", "{s}");
        }
        assert_eq!(without_marks("re:"), "");
        assert_eq!(without_marks("RE: Één afspraak"), "Één afspraak");
    }

    #[test]
    fn other_words_with_a_colon_stay() {
        for s in [
            "", ":", "Plan: phase 2", "Ré: déjà vu", "Reply needed", "r: x", "R:x", "i: x", "I:x", "Res: 12 rooms", "Pd: x", "Ilt: målinger i søen", "C: disk full",
            "RE[x]: a", "RE[]: a", "Order: RE: x", "12:30 lunch", "Ответственный за проект: Иван",
        ] {
            assert_eq!(without_marks(s), s);
        }
    }

    #[test]
    fn a_reply_has_one_re() {
        for (from, to) in [
            ("Plan", "RE: Plan"),
            ("Re: Plan", "Re: Plan"),
            ("Odp: Plan", "RE: Plan"),
            ("R: Plan", "RE: Plan"),
            ("AW: Plan", "RE: Plan"),
            ("RE: Odp: RE: Plan", "RE: Plan"),
            ("FW: Plan", "RE: FW: Plan"),
            ("Odp: PD: Plan", "RE: PD: Plan"),
            ("VS: Plan", "RE: VS: Plan"),
            ("", "RE: "),
            ("Odp:", "RE: "),
        ] {
            assert_eq!(for_reply(from), to, "{from}");
        }
    }

    #[test]
    fn a_forward_has_one_fw() {
        for (from, to) in [
            ("Plan", "FW: Plan"),
            ("Fwd: Plan", "Fwd: Plan"),
            ("PD: Plan", "FW: Plan"),
            ("I: Plan", "FW: Plan"),
            ("Odp: Plan", "FW: Odp: Plan"),
            ("RE: Plan", "FW: RE: Plan"),
        ] {
            assert_eq!(for_forward(from), to, "{from}");
        }
    }

    #[test]
    fn a_forward_is_seen() {
        assert!(is_forward("FW: x") && is_forward(" Fwd: x") && is_forward("PD: x") && is_forward("I: x"));
        assert!(!is_forward("RE: FW: x") && !is_forward("Forward plan") && !is_forward("i: x"));
    }
}
