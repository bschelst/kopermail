// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! When a call to the session was lost (outlook loaded again, the page hung) and not
//! refused by the server. Such a call is worth one more try.

/// The call got lost because the session loaded outlook again (token over), not
/// because the server refused: worth one more try.
pub(crate) fn session_reloading(e: &anyhow::Error) -> bool {
    let text = format!("{e:#}");
    ["navigated or closed", "did not finish loading", "the token is over"]
        .iter()
        .any(|m| text.contains(m))
}

/// A search lost on the way: the page loaded again, or it hung and the session
/// reloaded it. Search only reads so a second try does no harm.
pub(crate) fn search_lost(e: &anyhow::Error) -> bool {
    session_reloading(e) || session::is_hang(e)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_lost_call_in_a_reload_gets_a_second_try() {
        let lost = anyhow::anyhow!(
            "Runtime.evaluate failed: devtools: Inspected target navigated or closed"
        );
        assert!(super::session_reloading(&lost));
        let loading =
            anyhow::anyhow!("outlook did not finish loading in the session, no token for /x");
        assert!(super::session_reloading(&loading));
        assert!(!super::session_reloading(&anyhow::anyhow!("http 403 forbidden")));
    }

    #[test]
    fn a_hung_page_counts_as_lost_for_search_only() {
        let hang = anyhow::anyhow!("Runtime.evaluate timed out").context("mail text");
        assert!(super::search_lost(&hang));
        // the to do and mail text keep there old rule
        assert!(!super::session_reloading(&hang));
        // a server text with "timed out" in it is a real answer
        let server = anyhow::anyhow!("search gave http 504: the request timed out");
        assert!(!super::search_lost(&server));
    }
}
