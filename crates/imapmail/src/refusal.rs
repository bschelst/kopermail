// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Is an error a no of the server, or only a bad moment? The queue of offline changes
//! waits on a 5xx and gives up on a 4xx. With everything on 502 one change that could
//! never work kept all the others behind it for ever.

use crate::smtp::SendError;

/// a no for good, asking it again gives the same answer
const REFUSED: u16 = 422;
/// it is not here (any more)
const GONE: u16 = 404;
/// a bad moment (line, login, busy server): again later
const LATER: u16 = 502;

/// Something this account can never do, like a folder it does not have.
#[derive(Debug)]
pub(crate) struct Never(pub String);

impl std::fmt::Display for Never {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Never {}

/// A draft this run of the app does not know. The drafts are only in memory, so one of
/// before a restart is gone, and the mail code makes a new one on a 404.
#[derive(Debug)]
pub(crate) struct DraftGone;

impl std::fmt::Display for DraftGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("this draft is gone")
    }
}

impl std::error::Error for DraftGone {}

/// A login that did not work. Its cause can be a NO of the server too, but the user can
/// change the password, so what waits has to stay waiting.
#[derive(Debug)]
pub(crate) struct NoLogin(pub String);

impl std::fmt::Display for NoLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoLogin {}

/// The words of a NO that is over in a while (rfc 5530 codes and what servers write).
fn passes(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    ["unavailable", "inuse", "in use", "serverbug", "limit", "try again", "tempor", "too many", "timeout", "timed out"]
        .iter()
        .any(|w| t.contains(w))
}

/// The http status for an error of the worker.
pub(crate) fn status_of(e: &anyhow::Error) -> u16 {
    use async_imap::error::Error as Imap;
    if e.downcast_ref::<NoLogin>().is_some() {
        return LATER;
    }
    if e.downcast_ref::<DraftGone>().is_some() {
        return GONE;
    }
    match e.downcast_ref::<SendError>() {
        // a 4xx for a unknown one as well: the outbox may not send it again by itself
        Some(SendError::Refused(_) | SendError::Unknown(_)) => return REFUSED,
        Some(SendError::NotSent(_)) => return LATER,
        None => {}
    }
    if e.downcast_ref::<Never>().is_some() {
        return REFUSED;
    }
    match e.chain().find_map(|c| c.downcast_ref::<Imap>()) {
        Some(Imap::No(text) | Imap::Bad(text)) if !passes(text) => REFUSED,
        Some(Imap::Validate(_)) => REFUSED,
        _ => LATER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;
    use async_imap::error::Error as Imap;

    fn of(e: Imap) -> u16 {
        status_of(&Err::<(), _>(e).context("the move").unwrap_err())
    }

    #[test]
    fn a_no_of_the_server_is_final_a_broken_line_not() {
        assert_eq!(of(Imap::No("code: Some(TryCreate), info: no such mailbox".into())), REFUSED);
        assert_eq!(of(Imap::Bad("unknown command".into())), REFUSED);
        assert_eq!(of(Imap::ConnectionLost), LATER);
        assert_eq!(of(Imap::No("[UNAVAILABLE] backend is down, try again".into())), LATER);
        assert_eq!(status_of(&Never("no trash folder".into()).into()), REFUSED);
        assert_eq!(status_of(&anyhow::anyhow!("something odd")), LATER);
    }

    #[test]
    fn a_wrong_password_keeps_the_changes_waiting() {
        assert_eq!(status_of(&NoLogin("login refused".into()).into()), LATER);
    }

    #[test]
    fn a_mail_that_may_have_gone_is_not_tried_again() {
        assert_eq!(status_of(&SendError::Unknown("x".into()).into()), REFUSED);
        assert_eq!(status_of(&SendError::Refused("x".into()).into()), REFUSED);
        assert_eq!(status_of(&SendError::NotSent("x".into()).into()), LATER);
    }
}
