// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Text with links, broken in lines by us and not by ratatui: so we know where each link
//! lands on the screen and a click on it can open it. Used by the reader and the event.

use std::rc::Rc;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::ui::ACCENT;

/// a piece of text in one style, maybe a link
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

impl Piece {
    pub fn new(text: impl Into<String>, style: Style) -> Self {
        Self { text: text.into(), style, link: None }
    }
}

/// one line of the source, before it is broken to the width
pub type Row = Vec<Piece>;

/// the lines to draw, and per link: (line, column, width, address)
#[derive(Default)]
pub struct Laid {
    pub lines: Vec<Line<'static>>,
    /// one address is shared by all the words of its link
    pub links: Vec<(usize, u16, u16, Rc<str>)>,
}

/// the style of a link
pub fn link_style() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::UNDERLINED)
}

fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// A line of plain text, the web addresses in it as links.
pub fn linkify(line: &str, style: Style) -> Row {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(at) = find_url(rest) {
        let (before, from) = rest.split_at(at);
        if !before.is_empty() {
            out.push(Piece::new(before, style));
        }
        let end = from.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'')).unwrap_or(from.len());
        // a dot or a bracket at the end is the sentence, not the address
        let url = from[..end].trim_end_matches(['.', ',', ';', ':', ')', '!', '?', ']']);
        if url.len() <= "https://".len() {
            // only the scheme, no address after it
            out.push(Piece::new(&from[..end], style));
            rest = &from[end..];
        } else {
            out.push(Piece { text: url.to_owned(), style: link_style(), link: Some(url.to_owned()) });
            rest = &from[url.len()..];
        }
    }
    if !rest.is_empty() || out.is_empty() {
        out.push(Piece::new(rest, style));
    }
    out
}

fn find_url(s: &str) -> Option<usize> {
    ["https://", "http://", "mailto:"].iter().filter_map(|p| s.find(p)).min()
}

/// The rows broken on words to `max` columns. A word longer than the line is cut.
pub fn lay_out(rows: &[Row], max: u16) -> Laid {
    let max = usize::from(max.max(1));
    let mut laid = Laid::default();
    for row in rows {
        let mut line: Vec<Span<'static>> = Vec::new();
        let mut x = 0usize;
        // a line that came from breaking does not start with a space
        let mut wrapped = false;
        for piece in row {
            let link: Option<Rc<str>> = piece.link.as_deref().map(Rc::from);
            for word in words(&piece.text) {
                let blank = word.trim().is_empty();
                let w = width(word);
                if x > 0 && x + w > max {
                    if blank {
                        // the space at the end of a line is not needed
                        continue;
                    }
                    laid.lines.push(Line::from(std::mem::take(&mut line)));
                    x = 0;
                    wrapped = true;
                }
                if x == 0 && blank && wrapped {
                    continue;
                }
                for part in cut(word, max) {
                    let pw = width(&part);
                    if x > 0 && x + pw > max {
                        laid.lines.push(Line::from(std::mem::take(&mut line)));
                        x = 0;
                        wrapped = true;
                    }
                    if let Some(url) = &link {
                        laid.links.push((laid.lines.len(), x as u16, pw as u16, url.clone()));
                    }
                    line.push(Span::styled(part, piece.style));
                    x += pw;
                }
            }
        }
        laid.lines.push(Line::from(line));
    }
    laid
}

/// the words and the spaces between them, each on its own
fn words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut space = None;
    for (i, c) in s.char_indices() {
        let now = c.is_whitespace();
        if space.is_some_and(|was| was != now) {
            out.push(&s[start..i]);
            start = i;
        }
        space = Some(now);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// a word in parts of at most `max` columns
fn cut(word: &str, max: usize) -> Vec<String> {
    if width(word) <= max {
        return vec![word.to_owned()];
    }
    let mut parts = vec![String::new()];
    let mut w = 0;
    for c in word.chars() {
        let cw = width(c.encode_utf8(&mut [0; 4]));
        if w + cw > max && w > 0 {
            parts.push(String::new());
            w = 0;
        }
        if let Some(p) = parts.last_mut() {
            p.push(c);
        }
        w += cw;
    }
    parts
}

/// Draws the rows in `area` with `block` around, from line `scroll` on (kept so the
/// last page stays on screen). Gives the links that are on the screen now.
pub fn draw(f: &mut Frame, area: Rect, block: Block, rows: &[Row], scroll: &mut u16) -> Vec<(Rect, String)> {
    let inner = block.inner(area);
    let laid = lay_out(rows, inner.width);
    let total = u16::try_from(laid.lines.len()).unwrap_or(u16::MAX);
    *scroll = (*scroll).min(total.saturating_sub(inner.height));
    let top = usize::from(*scroll);
    let links = laid
        .links
        .iter()
        .filter(|(row, ..)| *row >= top && *row < top + usize::from(inner.height))
        .map(|(row, x, w, url)| {
            let y = inner.y + (row - top) as u16;
            (Rect::new(inner.x + x, y, (*w).min(inner.width.saturating_sub(*x)), 1), url.to_string())
        })
        .collect();
    f.render_widget(Paragraph::new(laid.lines).block(block).scroll((*scroll, 0)), area);
    links
}

/// What a click on a link does: a web address goes to the browser, nothing else does
/// (no file: or javascript: from a mail). Mail addresses give the address back.
pub enum Target {
    Web(String),
    Mail(String),
}

pub fn target(url: &str) -> Option<Target> {
    let url = url.trim();
    if url.chars().any(char::is_control) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(Target::Web(url.to_owned()));
    }
    let addr = lower.strip_prefix("mailto:").map(|_| &url[7..])?;
    // the address only, no ?subject=... or other headers from the mail
    let addr = addr.split('?').next().unwrap_or("");
    mail::bare_address(addr).map(|a| Target::Mail(a.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(row: &Row) -> Vec<(&str, bool)> {
        row.iter().map(|p| (p.text.as_str(), p.link.is_some())).collect()
    }

    #[test]
    fn addresses_in_text_become_links() {
        let r = linkify("see https://example.com/a. and mailto:x@y.org ok", Style::default());
        assert_eq!(
            texts(&r),
            vec![("see ", false), ("https://example.com/a", true), (". and ", false), ("mailto:x@y.org", true), (" ok", false)]
        );
        assert_eq!(texts(&linkify("no link", Style::default())), vec![("no link", false)]);
        assert_eq!(texts(&linkify("", Style::default())), vec![("", false)]);
        // only the scheme is no link
        assert_eq!(texts(&linkify("http:// x", Style::default())), vec![("http://", false), (" x", false)]);
    }

    #[test]
    fn a_link_knows_where_it_is_after_wrapping() {
        let rows = vec![linkify("aaa bbb https://x.org/long", Style::default())];
        let laid = lay_out(&rows, 10);
        // "aaa bbb" on line 0, the link on line 1 (18 chars, so in two parts: 10 and 8)
        assert_eq!(laid.lines.len(), 3);
        assert_eq!(laid.links[0], (1, 0, 10, "https://x.org/long".into()));
        assert_eq!(laid.links[1], (2, 0, 8, "https://x.org/long".into()));
    }

    #[test]
    fn only_web_and_mail_addresses_open() {
        assert!(matches!(target("https://a.b/c"), Some(Target::Web(_))));
        assert!(matches!(target("mailto:anna@example.com?subject=hi"), Some(Target::Mail(a)) if a == "anna@example.com"));
        assert!(target("javascript:alert(1)").is_none());
        assert!(target("file:///etc/passwd").is_none());
        assert!(target("https://a.b/\u{1b}[2J").is_none());
    }
}
