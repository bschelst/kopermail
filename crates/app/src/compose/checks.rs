// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The questions before Send: no subject, or the text talks about a file that is not
//! there.

/// Only what was written now, the quoted mail under a reply is cut off.
pub(super) fn own_part(text: &str) -> &str {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if quote_line(line) {
            return &text[..at];
        }
        at += line.len();
    }
    text
}

/// The first line of a quoted mail: outlook's line, an original message head or `>`.
pub(super) fn quote_line(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("________________")
        || t.starts_with("-----Original Message")
        || t.starts_with("-----Oorspronkelijk bericht")
        || t.starts_with('>')
}

/// "see the attached file", "in de bijlage" and the like.
pub(super) fn mentions_attachment(text: &str) -> bool {
    own_part(text)
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .any(|w| w.starts_with("attach") || w.starts_with("bijlage") || w == "bijgevoegd")
}

/// What to ask before sending, empty when all is fine.
pub(super) fn send_warnings(subject: &str, text: &str, has_files: bool) -> Vec<&'static str> {
    let mut out = Vec::new();
    if subject.trim().is_empty() {
        out.push("This mail has no subject.");
    }
    if !has_files && mentions_attachment(text) {
        out.push("The text mentions an attachment, but no file is attached.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_attachment_words() {
        assert!(mentions_attachment("See the attached file"));
        assert!(mentions_attachment("Attachment: report"));
        assert!(mentions_attachment("Zie de bijlage."));
        assert!(mentions_attachment("in de bijlagen vind je"));
        assert!(mentions_attachment("Het contract is bijgevoegd"));
        assert!(!mentions_attachment("Just a short note"));
        // part of an other word is no match
        assert!(!mentions_attachment("nobijlage reattach"));
    }

    #[test]
    fn quoted_mail_does_not_count() {
        let t = "Thanks!\n\n________________________________\nFrom: x\nSee attachment\n";
        assert_eq!(own_part(t), "Thanks!\n\n");
        assert!(!mentions_attachment(t));
        assert!(!mentions_attachment("ok\n> the attached file\n"));
    }

    #[test]
    fn warnings() {
        assert_eq!(send_warnings("Hi", "hello", false).len(), 0);
        assert_eq!(send_warnings("  ", "hello", false).len(), 1);
        assert_eq!(send_warnings("Hi", "see attached", false).len(), 1);
        assert_eq!(send_warnings("Hi", "see attached", true).len(), 0);
        assert_eq!(send_warnings("", "see bijlage", false).len(), 2);
    }
}
