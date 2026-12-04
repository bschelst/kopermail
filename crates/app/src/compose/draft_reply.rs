// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Draft a reply" in the AI panel of the mail window: the quoted mail of a reply
//! and the prompt for it. The panel next to a mail had it, the reply itself not.

use richtext::Doc;

/// the quoted mail can be long, the start is what a reply is about
const MAX_QUOTE: usize = 20_000;
const MAX_NOTES: usize = 5_000;

/// The text of the quoted mail (from the reply line or "-----Original" down), None when this
/// mail quotes nothing (a new mail).
pub(crate) fn quoted_part(doc: &Doc) -> Option<String> {
    let start = doc
        .blocks
        .iter()
        .position(|b| super::checks::quote_line(&b.text()))?;
    let text: String = doc.blocks[start..]
        .iter()
        .map(|b| b.text())
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(MAX_QUOTE).collect())
}

/// The question: a reply to the quoted mail, with the own notes when there are some.
pub(crate) fn prompt(quoted: &str, notes: &str) -> String {
    let notes: String = notes.trim().chars().take(MAX_NOTES).collect();
    let how = if notes.is_empty() {
        "Write a short, friendly reply to the mail below, in the language of that mail."
            .to_owned()
    } else {
        // the writer's own text decides the language: a dutch note on a english mail
        // came back in english, that was not asked
        format!(
            "Write a reply to the mail below, in the language of the writer's notes (not the \
             language of the quoted mail). Use these notes of the writer for what the reply \
             must say:\n{notes}"
        )
    };
    format!(
        "{how}\nAnswer with the reply text only: no subject line, no quote of the mail, \
         no explanation. Do not make up facts, dates or promises that are not in the notes \
         or the mail.\n\n---\n{quoted}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_go_in_the_prompt_and_an_empty_one_asks_for_a_short_reply() {
        let p = prompt("From: a@example.com\nHi", "  ok for friday ");
        assert!(p.contains("ok for friday"), "{p}");
        assert!(p.contains("language of the writer's notes"), "{p}");
        assert!(p.ends_with("From: a@example.com\nHi"), "{p}");
        let p = prompt("From: a@example.com\nHi", "   ");
        assert!(p.starts_with("Write a short, friendly reply"), "{p}");
    }

    #[test]
    fn a_long_quote_is_cut() {
        let doc = Doc::from_text(&format!("________________\nFrom: x@example.com\n{}", "y".repeat(30_000)));
        let q = quoted_part(&doc).unwrap();
        assert_eq!(q.chars().count(), MAX_QUOTE);
    }
}
