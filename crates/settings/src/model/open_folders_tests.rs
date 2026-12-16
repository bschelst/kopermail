// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn folders_are_closed_till_the_user_opens_one_and_that_is_kept() {
    let mut s = Settings::default();
    assert!(s.mail.open_folders.is_empty());
    s.mail.open_folders = ["inbox-id".to_owned(), String::new(), "x".repeat(2000)].into();
    let text = serde_json::to_string(&s.sanitized()).unwrap();
    let back: Settings = serde_json::from_str(&text).unwrap();
    assert!(back.mail.open_folders.iter().eq(["inbox-id"]));
}

#[test]
fn settings_of_before_have_no_open_folders() {
    let mut old = serde_json::to_value(Settings::default()).unwrap();
    old["mail"].as_object_mut().unwrap().remove("open_folders");
    let s: Settings = serde_json::from_value(old).unwrap();
    assert!(s.mail.open_folders.is_empty());
}
