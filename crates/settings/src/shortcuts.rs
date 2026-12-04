// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The own keyboard shortcuts: per command id the keys the user gave it. A command
//! that is not in the map keeps its default keys, an empty list means no key at all.
//! Here only the shape is checked, the app knows the ids and which keys are allowed.

use std::collections::BTreeMap;

/// command id -> keystrokes like "ctrl-shift-r" or a chord "ctrl-k ctrl-d"
pub type Shortcuts = BTreeMap<String, Vec<String>>;

/// more commands then this is a broken or hostile file
pub const MAX_SHORTCUT_ENTRIES: usize = 300;
/// keys per command
pub const MAX_KEYS_PER_COMMAND: usize = 4;
/// "ctrl-alt-shift-pagedown ctrl-alt-shift-pagedown" fits easy
const MAX_KEY_LEN: usize = 64;
const MAX_ID_LEN: usize = 64;
/// a chord is two strokes at most
pub const MAX_CHORD: usize = 2;

/// an id like "mail.reply" or "editor.select_all"
pub fn sane_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
}

/// the text of one key (maybe a chord): printable ascii, lower case kept as typed
pub fn sane_key(k: &str) -> bool {
    let strokes = k.split_whitespace().count();
    !k.trim().is_empty()
        && k.len() <= MAX_KEY_LEN
        && (1..=MAX_CHORD).contains(&strokes)
        && k.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

/// Drop what can not be right, keep at most the caps. Keys get trimmed and one space
/// between the strokes of a chord, doubles go.
pub fn clean_shortcuts(map: Shortcuts) -> Shortcuts {
    map.into_iter()
        .filter(|(id, _)| sane_id(id))
        .take(MAX_SHORTCUT_ENTRIES)
        .map(|(id, keys)| {
            let mut out: Vec<String> = Vec::new();
            for k in keys.iter().filter(|k| sane_key(k)) {
                let k = k.split_whitespace().collect::<Vec<_>>().join(" ");
                if !out.contains(&k) {
                    out.push(k);
                }
            }
            out.truncate(MAX_KEYS_PER_COMMAND);
            (id, out)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_ids_and_keys_go() {
        let mut m = Shortcuts::new();
        m.insert("mail.reply".into(), vec!["ctrl-r".into(), "  ctrl-k   ctrl-d ".into()]);
        m.insert("Bad Id".into(), vec!["ctrl-x".into()]);
        m.insert("mail.forward".into(), vec!["".into(), "a b c".into(), "ctrl-é".into()]);
        m.insert("mail.delete".into(), vec![]);
        let c = clean_shortcuts(m);
        assert_eq!(c.get("mail.reply"), Some(&vec!["ctrl-r".to_string(), "ctrl-k ctrl-d".to_string()]));
        assert!(!c.contains_key("Bad Id"));
        // all its keys were bad: the entry stays but empty (unbound)
        assert_eq!(c.get("mail.forward"), Some(&vec![]));
        assert_eq!(c.get("mail.delete"), Some(&vec![]));
    }

    #[test]
    fn caps_hold() {
        let mut m = Shortcuts::new();
        for i in 0..(MAX_SHORTCUT_ENTRIES + 50) {
            m.insert(format!("x.c{i}"), vec!["ctrl-a".into(); 1]);
        }
        m.insert(
            "a.many".into(),
            (1..=9).map(|i| format!("ctrl-{i}")).collect(),
        );
        let c = clean_shortcuts(m);
        assert_eq!(c.len(), MAX_SHORTCUT_ENTRIES);
        assert_eq!(c.get("a.many").map(Vec::len), Some(MAX_KEYS_PER_COMMAND));
        assert!(!sane_key(&"x".repeat(100)));
    }
}
