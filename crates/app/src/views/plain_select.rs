// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Show as plain text": the text as a view you can select and copy. The plain
//! StyledText before could not be selected at all.
//! It goes in as escaped html: every line its own <div> and leading spaces stay.
//! Markdown first, its hard break showed as a "\" at every line end. A <br> the
//! html view ignores, the lines ran together.

use gpui_kit::component::text::TextView;

pub(crate) fn esc_into(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        _ => out.push(c),
    }
}

/// the plain text of a mail as html that shows exactly that text
pub(crate) fn plain_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8 + 16);
    for line in text.lines() {
        out.push_str("<div>");
        let body = line.trim_start_matches([' ', '\t']);
        let lead = &line[..line.len() - body.len()];
        for c in lead.chars() {
            // a tab is 4 spaces wide, near enough for mail text
            let n = if c == '\t' { 4 } else { 1 };
            for _ in 0..n {
                out.push_str("&nbsp;");
            }
        }
        let body = body.trim_end();
        for c in body.chars() {
            esc_into(&mut out, c);
        }
        if body.is_empty() {
            // a empty div has no height, the empty line was gone
            out.push_str("&nbsp;");
        }
        out.push_str("</div>");
    }
    out
}

pub(crate) fn plain_view(id: &'static str, text: &str) -> TextView {
    TextView::html(id, plain_html(text))
        .selectable(true)
        .scrollable(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_marks_and_indents_stay_as_they_are() {
        let h = plain_html("Hi <all> & *you*\n\n    indented # x\nend");
        assert!(h.contains("<div>Hi &lt;all&gt; &amp; *you*</div><div>&nbsp;</div>"), "{h}");
        assert!(h.contains("<div>&nbsp;&nbsp;&nbsp;&nbsp;indented # x</div>"), "{h}");
        assert!(h.ends_with("<div>end</div>"), "{h}");
        assert!(!h.contains('\\'), "{h}");
    }

    #[test]
    fn a_tab_is_four_spaces() {
        assert!(plain_html("\tx").starts_with("<div>&nbsp;&nbsp;&nbsp;&nbsp;x"));
    }
}
