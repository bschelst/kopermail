// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeSet;

use settings::Shortcuts;

use super::keys::{self, KeyError};
use super::registry::{COMMANDS, EDITOR, MAIL, find};

/// the bindings as they were hard coded before the own shortcuts: (key, context, command)
const BEFORE: &[(&str, &str, &str)] = &[
    ("ctrl-n", MAIL, "mail.new"),
    ("ctrl-r", MAIL, "mail.reply"),
    ("ctrl-shift-r", MAIL, "mail.reply_all"),
    ("ctrl-f", MAIL, "mail.forward"),
    ("delete", MAIL, "mail.delete"),
    ("shift-delete", MAIL, "mail.delete_permanently"),
    ("ctrl-q", MAIL, "mail.toggle_read"),
    ("insert", MAIL, "mail.toggle_flag"),
    ("backspace", MAIL, "mail.archive"),
    ("down", MAIL, "mail.next"),
    ("up", MAIL, "mail.prev"),
    ("f9", MAIL, "app.sync"),
    ("f4", MAIL, "mail.find"),
    ("ctrl-e", MAIL, "app.search"),
    ("secondary-c", MAIL, "mail.copy_text"),
    ("secondary-a", MAIL, "mail.select_all_text"),
    ("secondary-p", MAIL, "mail.print"),
    ("ctrl-1", MAIL, "go.mail"),
    ("ctrl-2", MAIL, "go.calendar"),
    ("ctrl-3", MAIL, "go.people"),
    ("ctrl-4", MAIL, "go.todo"),
    ("ctrl-5", MAIL, "go.org"),
    ("ctrl-6", MAIL, "go.onedrive"),
    ("ctrl-7", MAIL, "go.stats"),
    ("backspace", EDITOR, "editor.backspace"),
    ("shift-backspace", EDITOR, "editor.backspace"),
    ("delete", EDITOR, "editor.delete"),
    ("ctrl-backspace", EDITOR, "editor.delete_word_left"),
    ("alt-backspace", EDITOR, "editor.delete_word_left"),
    ("ctrl-delete", EDITOR, "editor.delete_word_right"),
    ("alt-delete", EDITOR, "editor.delete_word_right"),
    ("enter", EDITOR, "editor.enter"),
    ("shift-enter", EDITOR, "editor.enter"),
    ("tab", EDITOR, "editor.tab"),
    ("shift-tab", EDITOR, "editor.shift_tab"),
    ("left", EDITOR, "editor.left"),
    ("right", EDITOR, "editor.right"),
    ("up", EDITOR, "editor.up"),
    ("down", EDITOR, "editor.down"),
    ("shift-left", EDITOR, "editor.select_left"),
    ("shift-right", EDITOR, "editor.select_right"),
    ("shift-up", EDITOR, "editor.select_up"),
    ("shift-down", EDITOR, "editor.select_down"),
    ("ctrl-left", EDITOR, "editor.word_left"),
    ("ctrl-right", EDITOR, "editor.word_right"),
    ("alt-left", EDITOR, "editor.word_left"),
    ("alt-right", EDITOR, "editor.word_right"),
    ("ctrl-shift-left", EDITOR, "editor.select_word_left"),
    ("ctrl-shift-right", EDITOR, "editor.select_word_right"),
    ("alt-shift-left", EDITOR, "editor.select_word_left"),
    ("alt-shift-right", EDITOR, "editor.select_word_right"),
    ("home", EDITOR, "editor.home"),
    ("end", EDITOR, "editor.end"),
    ("cmd-left", EDITOR, "editor.home"),
    ("cmd-right", EDITOR, "editor.end"),
    ("shift-home", EDITOR, "editor.select_home"),
    ("shift-end", EDITOR, "editor.select_end"),
    ("ctrl-home", EDITOR, "editor.doc_start"),
    ("ctrl-end", EDITOR, "editor.doc_end"),
    ("cmd-up", EDITOR, "editor.doc_start"),
    ("cmd-down", EDITOR, "editor.doc_end"),
    ("ctrl-shift-home", EDITOR, "editor.select_doc_start"),
    ("ctrl-shift-end", EDITOR, "editor.select_doc_end"),
    ("secondary-a", EDITOR, "editor.select_all"),
    ("secondary-c", EDITOR, "editor.copy"),
    ("secondary-x", EDITOR, "editor.cut"),
    ("secondary-v", EDITOR, "editor.paste"),
    ("secondary-z", EDITOR, "editor.undo"),
    ("secondary-shift-z", EDITOR, "editor.redo"),
    ("secondary-y", EDITOR, "editor.redo"),
    ("secondary-b", EDITOR, "editor.bold"),
    ("secondary-i", EDITOR, "editor.italic"),
    ("secondary-u", EDITOR, "editor.underline"),
];

/// the keys that were muted in a popup (modal.rs MAIL_KEYS)
const POPUP_BEFORE: &[&str] = &[
    "ctrl-n", "ctrl-r", "ctrl-shift-r", "ctrl-f", "delete", "shift-delete", "ctrl-q", "insert",
    "backspace", "down", "up", "f9", "f4", "ctrl-e", "secondary-c", "secondary-a",
];

fn canon(k: &str) -> String {
    keys::canonical(&keys::parse(k).expect("parses"))
}

fn ov(pairs: &[(&str, &[&str])]) -> Shortcuts {
    pairs
        .iter()
        .map(|(id, ks)| ((*id).to_owned(), ks.iter().map(|k| (*k).to_owned()).collect()))
        .collect()
}

#[test]
fn defaults_are_the_keys_of_before() {
    let none = Shortcuts::new();
    let now: BTreeSet<(String, &str, &str)> = COMMANDS
        .iter()
        .flat_map(|c| keys::keys_of(&none, c).into_iter().map(move |k| (k, c.context, c.id)))
        // f1, the ctrl+k ones and the mail tab keys are new, the rest must stay
        .filter(|(_, _, id)| {
            *id != "app.shortcuts"
                && *id != "editor.link"
                && *id != "app.jump"
                && !id.starts_with("tab.")
        })
        .collect();
    let before: BTreeSet<(String, &str, &str)> =
        BEFORE.iter().map(|(k, ctx, id)| (canon(k), *ctx, *id)).collect();
    assert_eq!(now, before);
    assert_eq!(keys::keys_of(&none, find("app.shortcuts").expect("f1")), vec!["f1"]);
    let muted: BTreeSet<String> = COMMANDS
        .iter()
        .filter(|c| c.masked_in_popup)
        .flat_map(|c| keys::keys_of(&none, c))
        .filter(|k| *k != secondary("k"))
        .collect();
    assert_eq!(muted, POPUP_BEFORE.iter().map(|k| canon(k)).collect());
}

#[test]
fn ids_are_unique_and_sane_and_defaults_pass_the_rules() {
    let ids: BTreeSet<&str> = COMMANDS.iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), COMMANDS.len());
    for c in COMMANDS {
        assert!(settings::sane_id(c.id), "{}", c.id);
        for k in c.defaults {
            assert!(keys::parse(k).is_ok(), "{k}");
            if !c.fixed {
                assert!(keys::check(c, k).is_ok(), "{} {k}", c.id);
            }
        }
    }
}

#[test]
fn bad_overrides_are_dropped() {
    let o = ov(&[
        ("mail.reply", &["ctrl-shift-y", "nonsense-key-", "ctrl-shift-y"]),
        ("mail.unknown", &["ctrl-u"]),
        ("editor.left", &["ctrl-l"]),
        ("mail.forward", &["j"]),
        ("mail.archive", &[]),
        ("go.mail", &["ctrl-k a b"]),
    ]);
    let (clean, problems) = keys::validated(&o);
    assert_eq!(clean.get("mail.reply"), Some(&vec!["ctrl-shift-y".to_owned()]));
    assert!(!clean.contains_key("mail.unknown"));
    // the typing keys of the editor can not be changed
    assert!(!clean.contains_key("editor.left"));
    // a plain letter would break typing: gone, the entry stays empty (no key)
    assert_eq!(clean.get("mail.forward"), Some(&vec![]));
    assert_eq!(clean.get("mail.archive"), Some(&vec![]));
    assert_eq!(clean.get("go.mail"), Some(&vec![]));
    assert!(problems.len() >= 4);
    // what the app binds: the good ones, unbound is unbound, fixed keeps its default
    let none = Shortcuts::new();
    assert_eq!(keys::keys_of(&o, find("mail.reply").expect("c")), vec!["ctrl-shift-y"]);
    assert!(keys::keys_of(&o, find("mail.archive").expect("c")).is_empty());
    let left = find("editor.left").expect("c");
    assert_eq!(keys::keys_of(&o, left), keys::keys_of(&none, left));
}

#[test]
fn chords_are_kept() {
    let o = ov(&[("mail.reply", &["ctrl-k r"])]);
    assert_eq!(keys::keys_of(&o, find("mail.reply").expect("c")), vec!["ctrl-k r"]);
    assert_eq!(keys::label("ctrl-k r"), "Ctrl+K then R");
}

#[test]
fn no_plain_typing_keys_in_text_contexts() {
    let reply = find("mail.reply").expect("c");
    let bold = find("editor.bold").expect("c");
    for k in ["a", "shift-a", "A", "1", "space", "shift-space", "/", "g i"] {
        assert_eq!(keys::check(reply, k), Err(KeyError::TypingKey), "{k}");
        assert_eq!(keys::check(bold, k), Err(KeyError::TypingKey), "{k}");
    }
    for k in ["ctrl-a", "alt-1", "f5", "ctrl-space", "ctrl-g i", "pagedown", "super-r"] {
        assert!(keys::check(reply, k).is_ok(), "{k}");
    }
    assert_eq!(keys::check(reply, "shift"), Err(KeyError::ModifierOnly));
    assert_eq!(keys::check(reply, "ctrl-a b c"), Err(KeyError::TooLong));
}

#[test]
fn delete_for_good_needs_a_modifier() {
    let gone = find("mail.delete_permanently").expect("c");
    for k in ["delete", "f8", "end"] {
        assert_eq!(keys::check(gone, k), Err(KeyError::NeedsModifier), "{k}");
    }
    assert!(keys::check(gone, "shift-delete").is_ok());
    assert!(keys::check(gone, "ctrl-d").is_ok());
    // a normal delete may be one key
    assert!(keys::check(find("mail.delete").expect("c"), "f8").is_ok());
}

#[test]
fn conflicts_in_the_same_context_only() {
    let none = Shortcuts::new();
    let ids = |v: Vec<&super::registry::Command>| v.iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(ids(keys::conflicts(&none, "mail.archive", "ctrl-r")), vec!["mail.reply"]);
    // secondary-c is ctrl-c, on a mac cmd-c
    assert_eq!(ids(keys::conflicts(&none, "mail.print", &secondary("c"))), vec!["mail.copy_text"]);
    // the editor has ctrl-b, the mail list not: no clash
    assert!(keys::conflicts(&none, "mail.reply", "ctrl-b").is_empty());
    // its own key is no clash
    assert!(keys::conflicts(&none, "mail.reply", "ctrl-r").is_empty());
    // a chord that starts with a key in use clashes
    assert_eq!(ids(keys::conflicts(&none, "mail.archive", "ctrl-r x")), vec!["mail.reply"]);
    // a key moved away is free
    let o = ov(&[("mail.reply", &["ctrl-shift-y"])]);
    assert!(keys::conflicts(&o, "mail.archive", "ctrl-r").is_empty());
}

#[test]
fn take_over_and_reset() {
    let none = Shortcuts::new();
    let archive = find("mail.archive").expect("c");
    let reply = find("mail.reply").expect("c");
    let o = keys::take_over(&none, archive, "ctrl-r", &[reply]);
    assert_eq!(keys::keys_of(&o, archive), vec!["ctrl-r"]);
    assert!(keys::keys_of(&o, reply).is_empty());
    assert!(keys::is_changed(&o, reply));
    // back to the defaults: the entry goes
    let o = keys::with_keys(&o, reply, vec!["ctrl-r".into()]);
    let o = keys::with_keys(&o, archive, vec!["backspace".into()]);
    assert!(o.is_empty());
}

#[test]
fn keycaps_read_well() {
    assert_eq!(keys::caps("ctrl-shift-r"), vec!["Ctrl", "Shift", "R"]);
    assert_eq!(keys::label("shift-delete"), "Shift+Del");
    assert_eq!(keys::label("f9"), "F9");
    let o = ov(&[("mail.toggle_read", &[])]);
    assert_eq!(super::with_hint("Mark as read", &o, "mail.toggle_read"), "Mark as read");
    assert_eq!(
        super::with_hint("Mark as read", &Shortcuts::new(), "mail.toggle_read"),
        "Mark as read (Ctrl+Q)"
    );
}

/// the key with "secondary": cmd on a mac, ctrl on the others (like gpui does)
fn secondary(key: &str) -> String {
    let m = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    format!("{m}-{key}")
}
