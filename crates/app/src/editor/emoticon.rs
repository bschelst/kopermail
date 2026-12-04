// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! :) to an emoji while typing. Only a whole word that is exactly a known emoticon,
//! followed by a space or punctuation, so "http://", "a:b", "10:30" and the inside of
//! a {{variable}} stay as they are.

use gpui::Context;
use richtext::Pos;

use super::{EditKind, RichEditor};

/// longest first where one is the start of another (":-)" before ":)" is not needed,
/// the match is on the whole word, but keep them grouped)
const EMOTICONS: &[(&str, &str)] = &[
    (":-)", "\u{1F642}"),
    (":)", "\u{1F642}"),
    ("(:", "\u{1F642}"),
    (":-(", "\u{1F641}"),
    (":(", "\u{1F641}"),
    (";-)", "\u{1F609}"),
    (";)", "\u{1F609}"),
    (":-D", "\u{1F603}"),
    (":D", "\u{1F603}"),
    ("xD", "\u{1F606}"),
    ("XD", "\u{1F606}"),
    (":-P", "\u{1F61B}"),
    (":P", "\u{1F61B}"),
    (":-p", "\u{1F61B}"),
    (":p", "\u{1F61B}"),
    (";-P", "\u{1F61C}"),
    (";P", "\u{1F61C}"),
    ("<3", "\u{2764}\u{FE0F}"),
    ("</3", "\u{1F494}"),
    (":-o", "\u{1F62E}"),
    (":o", "\u{1F62E}"),
    (":-O", "\u{1F62E}"),
    (":O", "\u{1F62E}"),
    (":'(", "\u{1F622}"),
    (":-|", "\u{1F610}"),
    (":|", "\u{1F610}"),
    (":-*", "\u{1F618}"),
    (":*", "\u{1F618}"),
    ("B-)", "\u{1F60E}"),
    ("8-)", "\u{1F60E}"),
    (":-/", "\u{1F615}"),
    ("^_^", "\u{1F60A}"),
];

/// The characters after an emoticon that make it turn.
pub(crate) fn is_trigger(c: char) -> bool {
    c.is_whitespace() || matches!(c, '.' | ',' | '!' | '?')
}

/// `before` is the text of the paragraph up to (not with) the typed `trigger`. When it
/// ends in a emoticon that is a word of its own: its length in bytes and the emoji.
pub(crate) fn match_end(before: &str, trigger: char) -> Option<(usize, &'static str)> {
    if !is_trigger(trigger) || before.is_empty() {
        return None;
    }
    // the last word: from the last whitespace on, so a url or "a:b" is one long word
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let word = before.get(start..)?;
    let emoji = EMOTICONS.iter().find(|(t, _)| *t == word).map(|(_, e)| *e)?;
    // inside an open {{ variable: leave it
    let open = before.rfind("{{");
    let close = before.rfind("}}");
    if let Some(o) = open
        && close.is_none_or(|c| c < o)
    {
        return None;
    }
    Some((word.len(), emoji))
}

impl RichEditor {
    /// Just typed a space or punctuation after :) and the like: the emoticon becomes
    /// the emoji, as a undo step of its own so Ctrl+Z gives the :) back.
    pub(super) fn auto_emoticon(&mut self, typed: &str, cx: &mut Context<Self>) {
        let mut chars = typed.chars();
        let (Some(trigger), None) = (chars.next(), chars.next()) else {
            return;
        };
        if !self.emoticons || self.has_selection() || !is_trigger(trigger) {
            return;
        }
        let head = self.doc.clamp(self.head);
        let Some(block) = self.doc.blocks.get(head.block) else {
            return;
        };
        let text = block.text();
        let Some(cut) = head.offset.checked_sub(trigger.len_utf8()) else {
            return;
        };
        let Some(before) = text.get(..cut) else {
            return;
        };
        let Some((len, emoji)) = match_end(before, trigger) else {
            return;
        };
        let Some(from) = cut.checked_sub(len) else {
            return;
        };
        let (a, b) = (Pos::new(head.block, from), Pos::new(head.block, cut));
        self.edit(EditKind::Other, cx, |e| {
            let style = e.doc.style_at(b);
            let at = e.doc.delete(a, b);
            let end = e.doc.insert(at, emoji, &style);
            let caret = Pos::new(end.block, end.offset + trigger.len_utf8());
            e.anchor = caret;
            e.head = caret;
        });
        // the next key starts a new undo step, not one with the emoji in it
        self.last_edit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smiley_after_a_space_turns() {
        assert_eq!(match_end("hi :)", ' '), Some((2, "\u{1F642}")));
        assert_eq!(match_end(":-)", '.'), Some((3, "\u{1F642}")));
        assert_eq!(match_end("so <3", '!'), Some((2, "\u{2764}\u{FE0F}")));
        assert_eq!(match_end("ok ;)", ','), Some((2, "\u{1F609}")));
        assert_eq!(match_end("x :D", '?'), Some((2, "\u{1F603}")));
        assert_eq!(match_end("wow :o", ' '), Some((2, "\u{1F62E}")));
        assert_eq!(match_end("pfff :P", '\n'), Some((2, "\u{1F61B}")));
    }

    #[test]
    fn no_trigger_no_change() {
        assert_eq!(match_end("hi :)", 'a'), None);
        assert_eq!(match_end("hi :)", ':'), None);
        assert_eq!(match_end("", ' '), None);
    }

    #[test]
    fn urls_and_words_stay() {
        assert_eq!(match_end("see http:/", ' '), None);
        assert_eq!(match_end("http://x.org/:)", ' '), None);
        assert_eq!(match_end("a:b", ' '), None);
        assert_eq!(match_end("at 10:30", ' '), None);
        assert_eq!(match_end("x:D", ' '), None);
        assert_eq!(match_end("Dad:P", ' '), None);
        assert_eq!(match_end("c:/temp", ' '), None);
    }

    #[test]
    fn inside_a_variable_stays() {
        assert_eq!(match_end("{{ :)", ' '), None);
        assert_eq!(match_end("{{name :)", ' '), None);
        // after a closed one it turns again
        assert_eq!(match_end("{{name}} :)", ' '), Some((2, "\u{1F642}")));
    }

    #[test]
    fn multibyte_text_before_is_fine() {
        assert_eq!(match_end("héé :)", ' '), Some((2, "\u{1F642}")));
        assert_eq!(match_end("\u{1F600}:)", ' '), None);
        assert_eq!(match_end("\u{00A0}:)", ' '), Some((2, "\u{1F642}")));
    }
}
