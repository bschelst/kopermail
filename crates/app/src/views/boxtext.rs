// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tables that came out of html as text: their lines are box drawing characters.

/// A character of the box drawing block, what a table drawn as text is made of.
pub(crate) fn is_box_line(c: char) -> bool {
    ('\u{2500}'..='\u{257F}').contains(&c)
}

/// The text without the drawn table: lines of only table lines go, the lines between
/// cells become spaces. For the moment a mail is still being drawn, a table there read
/// as a box of lines.
pub(crate) fn without_table_lines(text: &str) -> String {
    text.lines()
        .filter(|l| !(l.chars().any(is_box_line) && l.chars().all(|c| is_box_line(c) || c.is_whitespace())))
        .map(|l| {
            l.chars()
                .map(|c| if is_box_line(c) { ' ' } else { c })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The same for the rich text of a mail: lines of only table lines go, the other
/// table lines become spaces.
pub(crate) fn rich_without_table_lines(lines: &[mail::format::RichLine]) -> Vec<mail::format::RichLine> {
    let only_box = |l: &mail::format::RichLine| {
        let t = l.iter().flat_map(|s| s.text.chars());
        t.clone().any(is_box_line) && t.into_iter().all(|c| is_box_line(c) || c.is_whitespace())
    };
    lines
        .iter()
        .filter(|l| !only_box(l))
        .map(|l| {
            l.iter()
                .enumerate()
                .map(|(i, s)| {
                    let text: String = s.text.chars().map(|c| if is_box_line(c) { ' ' } else { c }).collect();
                    mail::format::Span {
                        text: if i == 0 { no_heading_marks(&text) } else { text },
                        ..s.clone()
                    }
                })
                .collect()
        })
        .collect()
}

/// "## This week" of the text version is a heading, the marks go.
fn no_heading_marks(text: &str) -> String {
    let body = text.trim_start();
    let hashes = body.chars().take_while(|c| *c == '#').count();
    match body[hashes..].strip_prefix(' ') {
        Some(rest) if (1..=6).contains(&hashes) => {
            format!("{}{rest}", &text[..text.len() - body.len()])
        }
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_marks_go_hashtags_stay() {
        assert_eq!(no_heading_marks("## This week"), "This week");
        assert_eq!(no_heading_marks("  ### Story 1"), "  Story 1");
        assert_eq!(no_heading_marks("#1 priority"), "#1 priority");
        assert_eq!(no_heading_marks("plain"), "plain");
    }

    #[test]
    fn rich_lines_lose_the_table_lines() {
        let span = |t: &str| mail::format::Span { text: t.into(), ..Default::default() };
        let lines = vec![
            vec![span("\u{2500}\u{2500}\u{252c}\u{2500}")],
            vec![span("HARBOUR WEEKLY"), span("\u{2502}Issue 48")],
            vec![span("")],
        ];
        let got = rich_without_table_lines(&lines);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0][1].text, " Issue 48");
    }

    #[test]
    fn table_lines_go_and_cells_stay_apart() {
        let t = "Hello\n\u{250c}\u{2500}\u{2500}\u{252c}\u{2500}\u{2510}\n\u{2502}a \u{2502}b\u{2502}\n\u{2514}\u{2500}\u{2534}\u{2500}\u{2518}\n\nBye";
        assert_eq!(without_table_lines(t), "Hello\n a  b\n\nBye");
        // plain text stays as it is
        assert_eq!(without_table_lines("one\n\ntwo"), "one\n\ntwo");
    }
}
