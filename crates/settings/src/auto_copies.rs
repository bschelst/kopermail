// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Automatic Cc and Bcc per account: addresses that go on every new mail, reply and
//! forward of that account when the compose opens. Kept per account id, edited as text
//! with one address per line, same rules as the Send from list.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// addresses per line (Cc or Bcc), a hand edited file can not make it endless
pub const MAX_AUTO_COPIES: usize = crate::MAX_SENDERS;
const MAX_COPY_ACCOUNTS: usize = 50;
const MAX_ACCOUNT_ID: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoCopies {
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
}

impl AutoCopies {
    pub fn is_empty(&self) -> bool {
        self.cc.is_empty() && self.bcc.is_empty()
    }
}

/// The lines of a box: the good addresses (each one time, at most MAX_AUTO_COPIES) and
/// how many were left out.
pub fn parse_copies(text: &str) -> (Vec<String>, usize) {
    crate::parse_senders(text)
}

/// Cc and Bcc both: an address in Cc is not put in Bcc too, Cc wins.
pub fn parse_auto_copies(cc: &str, bcc: &str) -> (AutoCopies, usize) {
    let (cc, bad_cc) = parse_copies(cc);
    let (bcc, bad_bcc) = parse_copies(bcc);
    let in_cc = |b: &String| cc.iter().any(|c| crate::sender_address(c) == crate::sender_address(b));
    let doubles = bcc.iter().filter(|b| in_cc(b)).count();
    let bcc: Vec<String> = bcc.iter().filter(|b| !in_cc(b)).cloned().collect();
    (AutoCopies { cc, bcc }, bad_cc + bad_bcc + doubles)
}

/// The map as it is loaded: only good lines and a sane size.
pub fn clean_auto_copies(map: BTreeMap<String, AutoCopies>) -> BTreeMap<String, AutoCopies> {
    map.into_iter()
        .filter(|(id, _)| !id.is_empty() && id.len() <= MAX_ACCOUNT_ID)
        .map(|(id, c)| (id, parse_auto_copies(&c.cc.join("\n"), &c.bcc.join("\n")).0))
        .filter(|(_, c)| !c.is_empty())
        .take(MAX_COPY_ACCOUNTS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_become_copies() {
        let (c, bad) = parse_auto_copies(
            "Boss <boss@example.com>\nnot an address\n",
            "archive@example.com\nBOSS@example.com\nx@localhost",
        );
        assert_eq!(c.cc, ["Boss <boss@example.com>"]);
        // boss is in cc already, not again in bcc
        assert_eq!(c.bcc, ["archive@example.com"]);
        assert_eq!(bad, 3);
        let many = (0..40).map(|i| format!("a{i}@b.c")).collect::<Vec<_>>().join("\n");
        assert_eq!(parse_auto_copies(&many, "").0.cc.len(), MAX_AUTO_COPIES);
    }

    #[test]
    fn a_hand_edited_map_is_cleaned() {
        let mut map = BTreeMap::new();
        map.insert(
            "primary".to_owned(),
            AutoCopies { cc: vec!["a@b.c".into(), "bad".into()], bcc: vec!["a@b.c".into()] },
        );
        map.insert(String::new(), AutoCopies { cc: vec!["a@b.c".into()], bcc: vec![] });
        map.insert("empty".to_owned(), AutoCopies { cc: vec!["bad".into()], bcc: vec![] });
        let clean = clean_auto_copies(map);
        assert_eq!(clean.len(), 1);
        assert_eq!(clean["primary"].cc, ["a@b.c"]);
        assert!(clean["primary"].bcc.is_empty());
    }

    #[test]
    fn old_file_without_the_field_loads() {
        let c: AutoCopies = serde_json::from_str("{}").unwrap();
        assert!(c.is_empty());
    }
}
