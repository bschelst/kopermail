// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn odd_entries_are_dropped() {
    let map: std::collections::BTreeMap<String, String> = [
        ("Ann@Example.com", "nl_NL"),
        ("no-at-sign", "nl_NL"),
        ("bob@x.com", "../../x"),
        ("eve@x.com", ""),
        ("a b@x.com", "de_DE"),
    ]
    .into_iter()
    .map(|(a, l)| (a.to_owned(), l.to_owned()))
    .collect();
    let out = spell_by_recipient(map);
    assert_eq!(out.len(), 1);
    assert_eq!(out.get("ann@example.com").map(String::as_str), Some("nl_NL"));
}
