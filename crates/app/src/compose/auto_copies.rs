// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Automatic Cc and Bcc of an account (Settings > Account): put in a new mail, reply
//! or forward when the compose opens, as normal tokens so the user can take them out.
//! A saved draft is not touched, it has what it had. Mail the app sends by itself (read
//! receipts, invitation answers) does not go through here.

use super::AddressField;
use super::recips::{Recipients, key_of};

/// The copies of an account, only the ones that are a real address.
pub(crate) fn copies_for(
    map: &std::collections::BTreeMap<String, settings::AutoCopies>,
    account: &str,
) -> (Vec<String>, Vec<String>) {
    let good = |l: &[String]| -> Vec<String> {
        l.iter()
            .filter(|a| mail::bare_address(a).is_some())
            .take(settings::MAX_AUTO_COPIES)
            .cloned()
            .collect()
    };
    map.get(account).map(|c| (good(&c.cc), good(&c.bcc))).unwrap_or_default()
}

/// The person goes on no line yet.
fn goes_to(r: &Recipients, key: &str) -> bool {
    [AddressField::To, AddressField::Cc, AddressField::Bcc]
        .iter()
        .any(|f| r.list(*f).iter().any(|x| key_of(x) == key))
}

/// Puts the copies in Cc and Bcc, never an address the mail goes to already. Gives
/// the keys of what was put, so a later fill of the reply people can drop doubles.
pub(super) fn add_copies(r: &mut Recipients, cc: &[String], bcc: &[String]) -> Vec<String> {
    let mut put = Vec::new();
    for (f, list) in [(AddressField::Cc, cc), (AddressField::Bcc, bcc)] {
        for a in list {
            let key = key_of(a);
            if !goes_to(r, &key) && r.add(f, a) {
                put.push(key);
            }
        }
    }
    put
}

/// The copies that are in a saved mail since it was made: the keys of those.
pub(super) fn there_already(r: &Recipients, cc: &[String], bcc: &[String]) -> Vec<String> {
    let on = |list: &[String], key: &String| list.iter().any(|x| &key_of(x) == key);
    let keys = |l: &[String]| l.iter().map(|a| key_of(a)).collect::<Vec<_>>();
    let mut out: Vec<String> = keys(cc).into_iter().filter(|k| on(&r.cc, k)).collect();
    out.extend(keys(bcc).into_iter().filter(|k| on(&r.bcc, k)));
    out
}

/// This address was put in as a automatic copy, not by the user.
pub(super) fn is_auto(address: &str, auto: &[String]) -> bool {
    auto.contains(&key_of(address))
}

/// The reply people came in after the copies: a copy that is now also in To (or in Cc
/// for a Bcc one) goes out of its own line, the person gets the mail one time.
pub(super) fn drop_doubles(r: &mut Recipients, auto: &[String]) {
    let to: Vec<String> = r.to.iter().map(|x| key_of(x)).collect();
    r.cc.retain(|x| {
        let k = key_of(x);
        !(auto.contains(&k) && to.contains(&k))
    });
    let to_cc: Vec<String> = r.to.iter().chain(&r.cc).map(|x| key_of(x)).collect();
    r.bcc.retain(|x| {
        let k = key_of(x);
        !(auto.contains(&k) && to_cc.contains(&k))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(l: &[&str]) -> Vec<String> {
        l.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn a_typed_copy_is_not_automatic() {
        let mut r = Recipients::default();
        let auto = add_copies(&mut r, &s(&["Team <team@example.com>"]), &[]);
        assert!(is_auto("team@example.com", &auto));
        assert!(!is_auto("list@example.com", &auto));
    }

    #[test]
    fn a_saved_mail_knows_its_copies() {
        let r = Recipients::from_lists(&s(&["ann@x.com"]), &s(&["bob@x.com"]), &s(&["log@x.com"]));
        let got = there_already(&r, &s(&["ann@x.com", "boss@x.com"]), &s(&["LOG@x.com"]));
        assert_eq!(got, [key_of("log@x.com")]);
    }

    #[test]
    fn copies_go_in_once() {
        let mut r = Recipients::from_lists(&s(&["Boss <BOSS@x.com>"]), &[], &[]);
        let put = add_copies(&mut r, &s(&["boss@x.com", "team@x.com"]), &s(&["archive@x.com", "team@x.com"]));
        // boss is in To already, team only in Cc
        assert_eq!(r.cc, s(&["team@x.com"]));
        assert_eq!(r.bcc, s(&["archive@x.com"]));
        assert_eq!(put, s(&["team@x.com", "archive@x.com"]));
    }

    #[test]
    fn reply_people_win_over_a_copy() {
        let mut r = Recipients::from_lists(&[], &[], &[]);
        let put = add_copies(&mut r, &s(&["team@x.com"]), &s(&["archive@x.com"]));
        // then the server says who the reply goes to
        r.to = s(&["Team <team@x.com>"]);
        r.cc.push("archive@x.com".into());
        r.cc.push("typed@x.com".into());
        drop_doubles(&mut r, &put);
        assert_eq!(r.cc, s(&["archive@x.com", "typed@x.com"]));
        assert!(r.bcc.is_empty());
    }

    #[test]
    fn a_typed_double_is_not_touched() {
        let mut r = Recipients::from_lists(&s(&["a@x.com"]), &s(&["a@x.com"]), &[]);
        drop_doubles(&mut r, &[]);
        assert_eq!(r.cc, s(&["a@x.com"]));
    }

    #[test]
    fn only_real_addresses_come_from_the_settings() {
        let mut map = std::collections::BTreeMap::new();
        map.insert(
            "a".to_owned(),
            settings::AutoCopies { cc: s(&["ok@x.com", "no"]), bcc: s(&["b@y.org"]) },
        );
        assert_eq!(copies_for(&map, "a"), (s(&["ok@x.com"]), s(&["b@y.org"])));
        assert_eq!(copies_for(&map, "other"), (vec![], vec![]));
    }
}
