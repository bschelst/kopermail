// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Why a send failed and if it may be tried again.

use lang::{tk, tr};
use super::*;

/// What a failed send means for the mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// nothing reached the server (no session, the session stopped): wait and try again
    NotSent,
    /// it broke on the way (timeout, connection, 5xx, throttled): try again later. After
    /// a timeout the server may have sent it anyway, a retry can make a second copy
    Transient,
    /// the server said no (bad address, 4xx, mail too big) or the app can not build it:
    /// the user must fix it, no retry
    Rejected,
}

/// What to do with a mail after the look in Sent Items.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CheckStep {
    /// it went out already: the row goes, these leftover drafts too
    Done { remove: Vec<String> },
    /// not there: send it (again), drafts of the broken try go first
    Send { remove: Vec<String> },
    /// the check itself broke (still offline): do not send, keep waiting
    Wait,
}

/// What a broken look in Sent Items means.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CheckFailure {
    /// nothing answered (no session): wait, it is not a try
    Wait,
    /// a timeout or 5xx while the session is there: wait, but it counts as a try
    CountAndWait,
    /// the account can not answer it (a 4xx, or MAX_TRIES of them): send without
    GoBlind,
}

/// The rule, kept simple on purpose:
/// - an http status in the text (the session writes "... gave http 404: ..."):
///   408, 425, 429 and 5xx except 501 are transient, every other status is refused.
///   An imap account puts its smtp/imap errors under 502, so those are retried
///   (MAX_TRIES stops a smtp "no" from going on for ever).
/// - no status: the known texts of the session for "not running" are NotSent, the ones
///   for timeouts and a broken connection Transient. Anything else (a check of the
///   draft, a PGP error) is refused, a retry would give the same answer.
pub(crate) fn classify(e: &anyhow::Error) -> Failure {
    let text = format!("{e:#}");
    if let Some(status) = http_status(&text) {
        return match status {
            408 | 425 | 429 | 500 | 502..=599 => Failure::Transient,
            _ => Failure::Rejected,
        };
    }
    let lower = text.to_ascii_lowercase();
    const NOT_SENT: [&str; 2] = ["session is not running", "wants a sign-in"];
    const TRANSIENT: [&str; 7] = [
        "stopped before it answered",
        "no answer within",
        "timed out",
        "timeout",
        "connection closed",
        "fetch in page failed",
        "connection reset",
    ];
    if NOT_SENT.iter().any(|t| lower.contains(t)) {
        Failure::NotSent
    } else if TRANSIENT.iter().any(|t| lower.contains(t)) {
        Failure::Transient
    } else {
        Failure::Rejected
    }
}

/// the start of the code in every error the imap and pop worker gives
const IMAP_ANSWER: &str = "\"code\":\"imap";

/// The smtp server had the mail and then the line broke. Sent has no copy to look at on
/// these accounts (the app makes it itself, after the send), so only the user can tell.
pub(super) fn unconfirmed(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains(imapmail::UNCONFIRMED)
}

/// After these the server may have the mail already, a retry can send it twice.
pub(super) fn ambiguous(e: &anyhow::Error) -> bool {
    let lower = format!("{e:#}").to_ascii_lowercase();
    // the imap worker answered: it knows if the mail went, and says so (see unconfirmed)
    if lower.contains(IMAP_ANSWER) {
        return false;
    }
    // the files of the original did not come: it stopped before the send
    if lower.starts_with(crate::compose::orig_files::ORIGINALS_NOT_IN) {
        return false;
    }
    [
        "no answer within",
        "timed out",
        "timeout",
        "stopped before it answered",
        // the page or the browser went away while it waited for the answer
        "connection closed",
        "connection reset",
        "fetch in page failed",
    ]
    .iter()
    .any(|t| lower.contains(t))
        || http_status(&lower).is_some_and(|s| s >= 500)
}

/// "... gave http 404: ..." or "http 404" to 404.
fn http_status(text: &str) -> Option<u16> {
    let mut rest = text;
    while let Some(i) = rest.find("http ") {
        let tail = &rest[i + 5..];
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if digits.len() == 3 {
            return digits.parse().ok();
        }
        rest = tail;
    }
    None
}

/// The draft of the compose (`keep`) is the one the retry uses, that one never goes.
pub(crate) fn after_check(res: &anyhow::Result<mail::SentCheck>, keep: Option<&str>) -> CheckStep {
    match res {
        Err(_) => CheckStep::Wait,
        Ok(c) if c.sent => CheckStep::Done {
            remove: c.drafts.clone(),
        },
        Ok(c) => CheckStep::Send {
            remove: c
                .drafts
                .iter()
                .filter(|d| Some(d.as_str()) != keep)
                .cloned()
                .collect(),
        },
    }
}

pub(crate) fn check_failure(e: &anyhow::Error, tries: u32) -> CheckFailure {
    match classify(e) {
        Failure::NotSent => CheckFailure::Wait,
        Failure::Transient if tries + 1 < MAX_TRIES => CheckFailure::CountAndWait,
        Failure::Transient | Failure::Rejected => CheckFailure::GoBlind,
    }
}

/// The bell line of a refused mail. A known server code gets plain words, the code
/// self goes to the detail line (see refused_text)
pub(crate) fn refused_title(why: &str) -> String {
    match plain_reason(why) {
        _ if maybe_out(why) => tr!("1 mail may have gone out, look before you send it again").to_owned(),
        Some(plain) => tr!("1 mail not sent: {why}", why = plain),
        None => tr!("1 mail not sent: {why}", why = short_why(why)),
    }
}

/// The detail line under refused_title: where the mail waits, and the raw answer of
/// the server when the title shows the plain words in stead
pub(crate) fn refused_text(from: &str, why: &str) -> String {
    match plain_reason(why) {
        Some(_) => tr!("From {from}, it waits in the Local outbox. Server: {why}", from = from, why = short_why(why)),
        None => tr!("From {from}, it waits in the Local outbox", from = from),
    }
}

/// The reason of a mail that waits because an earlier try went, or may have went, out.
pub(crate) const WENT_BEFORE: &str =
    tk!("an earlier version of this mail went out already, it is in Sent. Send again only when this one has to go too");

/// The same, and the draft that went had something this mail does not have by itself.
pub(crate) const WENT_BEFORE_FILES: &str =
    tk!("an earlier version of this mail went out already, it is in Sent. Files or the quoted mail of it are not in this one any more: open it and add them before you send it again");

pub(crate) fn maybe_out(why: &str) -> bool {
    why == imapmail::MAYBE_SENT || why == WENT_BEFORE || why == WENT_BEFORE_FILES || why == super::merge::STOPPED
}

/// The reasons we write our self. They stay english in the outbox row, so the checks above
/// also work after a change of language, and only the screen shows them translated.
const OURS: [&str; 5] = [
    // the same text as imapmail::MAYBE_SENT, a test holds them equal
    tk!("the mail server did not confirm this mail, it may have gone out already. Ask the receiver or look in the webmail before you send it again"),
    WENT_BEFORE,
    WENT_BEFORE_FILES,
    super::merge::STOPPED,
    tk!("it was open to change it when Kopermail stopped"),
];

/// Our own mail servers (imap, pop) answer in the json shape of outlook. The words in it
/// are for the user, the path and the brackets are not
pub(crate) fn said(why: &str) -> String {
    if let Some(ours) = OURS.iter().find(|t| **t == why) {
        return lang::text(ours).to_owned();
    }
    why.find('{')
        .and_then(|i| serde_json::from_str::<serde_json::Value>(&why[i..]).ok())
        .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| why.to_owned())
}

fn short_why(why: &str) -> String {
    said(why).chars().take(120).collect()
}

/// Plain words for the answers a user sees most, None for the rest
fn plain_reason(why: &str) -> Option<&'static str> {
    let w = why.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| w.contains(k));
    if has(&["http 403", "accessdenied", "access denied"]) {
        Some(tr!("the server refused access"))
    } else if has(&["http 401", "unauthorized", "authentication failed"]) {
        Some(tr!("sign in again"))
    } else if has(&["quota", "mailbox full", "552 "]) {
        Some(tr!("the mailbox is full"))
    } else if has(&["timed out", "timeout"]) {
        Some(tr!("the server did not answer in time"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_reasons_are_known_word_for_word() {
        assert_eq!(OURS[0], imapmail::MAYBE_SENT);
        assert!(OURS[..4].iter().all(|why| maybe_out(why)));
        assert!(!maybe_out(OURS[4]));
        assert_eq!(said("bad address"), "bad address");
    }
}
