// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn newest_first_once_and_capped() {
    let mut m = Mail::default();
    for i in 0..30u32 {
        let e = char::from_u32(0x1F600 + i).map(String::from).unwrap_or_default();
        m.push_recent_emoji(&e);
    }
    m.push_recent_emoji("\u{1F601}");
    assert_eq!(m.emoji_recent.len(), MAX_RECENT_EMOJI);
    assert_eq!(m.emoji_recent[0], "\u{1F601}");
    assert_eq!(m.emoji_recent.iter().filter(|e| *e == "\u{1F601}").count(), 1);
}

#[test]
fn junk_is_not_kept() {
    let mut m = Mail::default();
    m.push_recent_emoji("");
    m.push_recent_emoji("a b");
    m.push_recent_emoji("this is far too long for an emoji");
    assert!(m.emoji_recent.is_empty());
    let kept = recent_emoji(vec!["\u{1F600}".into(), "\u{1F600}".into(), "x\ny".into()]);
    assert_eq!(kept, vec!["\u{1F600}".to_string()]);
}

#[test]
fn old_files_get_the_replace_on() {
    let m: Mail = serde_json::from_str("{}").expect("parse");
    assert!(m.emoticons);
}
