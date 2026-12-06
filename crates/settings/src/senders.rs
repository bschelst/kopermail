// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Other From addresses of an account (aliases, send as): picked in the From line of a
//! new mail. Kept per account id, edited as text with one address per line:
//! `Bart <bart@example.com>` or a bare address.

use std::collections::BTreeMap;

pub const MAX_SENDERS: usize = 20;
/// accounts with a list, a hand edited file can not grow it without end
const MAX_SENDER_ACCOUNTS: usize = 50;
const MAX_ACCOUNT_ID: usize = 200;

/// The bare address of a line, lower case: the key for the same address twice.
pub fn sender_address(entry: &str) -> String {
    let e = entry.trim();
    let a = match (e.find('<'), e.rfind('>')) {
        (Some(a), Some(b)) if a < b => &e[a + 1..b],
        _ => e,
    };
    a.trim().to_ascii_lowercase()
}

/// The address can go in a From: a dot in the domain, not at its start or end, the
/// same rule the sending uses. Else the alias was saved and every send failed later.
fn sendable(addr: &str) -> bool {
    let Some((_, domain)) = addr.rsplit_once('@') else {
        return false;
    };
    addr.len() <= 254 && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

/// The lines of the box: the good ones (each address one time, at most MAX_SENDERS)
/// and how many were left out.
pub fn parse_senders(text: &str) -> (Vec<String>, usize) {
    let mut out: Vec<String> = Vec::new();
    let mut bad = 0;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let fine = crate::contact_groups::good_member(line)
            && sendable(&sender_address(line))
            && out.len() < MAX_SENDERS
            && !out.iter().any(|o| sender_address(o) == sender_address(line));
        if fine {
            out.push(line.to_owned());
        } else {
            bad += 1;
        }
    }
    (out, bad)
}

/// Back to the text of the box.
pub fn senders_text(list: &[String]) -> String {
    list.join("\n")
}

/// The map as it is loaded: only good lines and a sane size.
pub fn clean_senders(map: BTreeMap<String, Vec<String>>) -> BTreeMap<String, Vec<String>> {
    map.into_iter()
        .filter(|(id, _)| !id.is_empty() && id.len() <= MAX_ACCOUNT_ID)
        .map(|(id, list)| (id, parse_senders(&senders_text(&list)).0))
        .filter(|(_, list)| !list.is_empty())
        .take(MAX_SENDER_ACCOUNTS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_become_senders() {
        let (list, bad) = parse_senders(
            "Bart <bart@example.com>\n\n  info@example.com \nnot an address\nBART@example.com\nx <a@b.c> extra",
        );
        assert_eq!(list, ["Bart <bart@example.com>", "info@example.com"]);
        assert_eq!(bad, 3);
        // no dot in the domain: the sending says no to it, so here too
        assert_eq!(parse_senders("bart@localhost\na@.com\nb@x.").1, 3);
        assert_eq!(sender_address(" Bart <Bart@Example.com> "), "bart@example.com");
    }

    #[test]
    fn a_hand_edited_file_is_cleaned() {
        let mut map = BTreeMap::new();
        map.insert("primary".to_owned(), vec!["a@b.c".to_owned(), "bad".to_owned()]);
        map.insert(String::new(), vec!["a@b.c".to_owned()]);
        map.insert("empty".to_owned(), vec!["bad".to_owned()]);
        let clean = clean_senders(map);
        assert_eq!(clean.len(), 1);
        assert_eq!(clean["primary"], ["a@b.c"]);
        let many = (0..30).map(|i| format!("a{i}@b.c")).collect::<Vec<_>>().join("\n");
        assert_eq!(parse_senders(&many).0.len(), MAX_SENDERS);
    }
}
