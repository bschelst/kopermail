// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The preview line of the mail list without the marks of the text version: "## ",
//! "**", "[hero]" of a picture, "[text](url)" of a link. Mails from any server get
//! their preview from that text, so the marks showed up in the list.

/// a bracket group up to this long without a space is a picture name or a note
/// number, not text
const TAG_MAX: usize = 30;

/// The text with the marks taken out, the words with one space between them.
pub(crate) fn strip_marks(text: &str) -> String {
    let no_links = links_out(text);
    no_links
        .split(char::is_whitespace)
        .filter_map(clean_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// One word without bold, code and heading marks. None when nothing is left.
fn clean_word(w: &str) -> Option<String> {
    let t = w.replace("**", "").replace("__", "").replace('`', "");
    let only_marks = !t.is_empty() && t.chars().all(|c| matches!(c, '#' | '*' | '>' | '='));
    if only_marks {
        return None;
    }
    // "#hash" stays, "##" alone was a heading
    Some(t).filter(|t| !t.chars().all(is_filler))
}

/// Signs that draw nothing. A newsletter fills its preview with hundreds of them so the rest
/// of the mail does not show, and the row had only a loose "…" then. Between letters they
/// stay, emoji and some scripts need them.
fn is_filler(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}' | '\u{ffa0}')
}

/// "[text](url)" to "text", "![alt](url)" and short "[alt]" out, "[a longer note]"
/// keeps its words.
fn links_out(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']').map(|c| open + c) else {
            break;
        };
        let image = open > 0 && rest[..open].ends_with('!');
        let before = if image { &rest[..open - 1] } else { &rest[..open] };
        out.push_str(before);
        let inner = &rest[open + 1..close];
        let mut after = &rest[close + 1..];
        // a link target right behind it goes too
        let has_target = after.starts_with('(') && after.find(')').is_some();
        if has_target {
            let end = after.find(')').unwrap_or(0);
            after = &after[end + 1..];
        }
        let tag = !inner.contains(' ') && inner.chars().count() <= TAG_MAX;
        if !image && (has_target || !tag) {
            out.push_str(inner);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(t: &str) -> String {
        strip_marks(t).split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_newsletter_line_of_round_4() {
        assert_eq!(
            flat("HARBOUR WEEKLY Issue 48 · made-up news [hero] ## This week at the port"),
            "HARBOUR WEEKLY Issue 48 · made-up news This week at the port"
        );
    }

    #[test]
    fn bold_links_and_pictures() {
        assert_eq!(flat("**Big** news, see [the plan](https://x.example.com/p)"), "Big news, see the plan");
        assert_eq!(flat("logo ![logo](cid:1) hello"), "logo hello");
        assert_eq!(flat("note [1] and [a longer remark here]"), "note and a longer remark here");
        assert_eq!(flat("> quoted * item `code`"), "quoted item code");
    }

    #[test]
    fn plain_text_stays_as_it_is() {
        assert_eq!(flat("Price is 5 € #42 a-b"), "Price is 5 € #42 a-b");
        assert_eq!(flat("open [ bracket"), "open [ bracket");
        assert_eq!(flat(""), "");
    }

    #[test]
    fn the_filler_of_a_newsletter_is_no_text() {
        let filler = "\u{34f} \u{200c}\u{a0}\u{feff} \u{ad}".repeat(40);
        assert_eq!(flat(&format!("Your order {filler}")), "Your order");
        assert_eq!(flat(&filler), "");
        // the joiner inside a family emoji stays
        let family = "\u{1f468}\u{200d}\u{1f469}";
        assert_eq!(flat(family), family);
    }
}
