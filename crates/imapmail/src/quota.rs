// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The size of the mailbox: GETQUOTAROOT INBOX (rfc 2087). Only the STORAGE resource
//! counts, in units of 1024 bytes. A server without QUOTA gives no size.

use async_imap::types::{Quota, QuotaResourceName};
use serde_json::{Value, json};

/// a limit this high is "no limit" (some servers send the max of a 64 bit number)
const NO_LIMIT_KIB: u64 = u64::MAX / 1024;

/// (used, limit) in bytes out of the QUOTA answers. With more roots the first one
/// with a STORAGE resource wins, that is the root of INBOX.
pub fn storage(quotas: &[Quota]) -> Option<(u64, Option<u64>)> {
    quotas.iter().find_map(|q| {
        q.resources
            .iter()
            .find(|r| r.name == QuotaResourceName::Storage)
            .map(|r| {
                let used = r.usage.saturating_mul(1024);
                let limit = (r.limit > 0 && r.limit < NO_LIMIT_KIB).then(|| r.limit * 1024);
                (used, limit)
            })
    })
}

/// The answer for the mail code, as mail::size::parse_quota reads it.
pub fn answer(found: Option<(u64, Option<u64>)>) -> Value {
    match found {
        Some((used, limit)) => json!({"Used": used, "Limit": limit}),
        None => json!({"Used": null, "Limit": null}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_imap::imap_proto::Response;

    fn parse(line: &str) -> Quota {
        match Response::parse(line.as_bytes()) {
            Ok((_, Response::Quota(q))) => Quota::from(q),
            other => panic!("no quota: {other:?}"),
        }
    }

    #[test]
    fn storage_line_in_kib_to_bytes() {
        // like gmail answers it
        let q = parse("* QUOTA \"\" (STORAGE 2202010 15728640)\r\n");
        assert_eq!(storage(&[q]), Some((2_202_010 * 1024, Some(15_728_640 * 1024))));
    }

    #[test]
    fn message_count_only_is_no_size() {
        let q = parse("* QUOTA \"User quota\" (MESSAGE 10 1000)\r\n");
        assert_eq!(storage(&[q]), None);
        assert_eq!(storage(&[]), None);
    }

    #[test]
    fn storage_next_to_message_and_no_real_limit() {
        let q = parse("* QUOTA \"\" (MESSAGE 3 0 STORAGE 12 0)\r\n");
        assert_eq!(storage(&[q]), Some((12 * 1024, None)));
    }

    #[test]
    fn the_answer_json() {
        assert_eq!(answer(Some((5, None))), json!({"Used": 5, "Limit": null}));
        assert_eq!(answer(None)["Used"], Value::Null);
        // and the mail code reads it back
        assert_eq!(
            mail::size::parse_quota(&answer(Some((5, Some(9))))),
            Some(mail::MailboxSize { used: 5, limit: Some(9) })
        );
        assert_eq!(mail::size::parse_quota(&answer(None)), None);
    }
}
