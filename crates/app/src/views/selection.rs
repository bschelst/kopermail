// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Selecting text on a drawn mail. The mail is a picture, the renderer gives the text
//! pieces with their place on it; a drag selects the pieces between start and end, cut
//! at the character under the mouse. Copy joins them back with line breaks.

use lang::tr;
use session::TextBox;

/// Where a point on the picture falls: piece and character in it.
pub type Spot = (usize, usize);

fn chars(t: &TextBox) -> usize {
    t.text.chars().count()
}

/// How wide a letter is against the others, in the shape of Arial (most mail fonts are
/// close to it). With all letters equally wide the light came next to the word.
fn letter_width(c: char) -> f32 {
    let units: u16 = match c {
        'i' | 'j' | 'l' => 222,
        '\'' => 191,
        '|' => 260,
        ' ' | '\u{a0}' | '!' | ',' | '.' | '/' | ':' | ';' | 'I' | '[' | '\\' | ']' | 'f' | 't' => {
            278
        }
        '(' | ')' | '-' | '`' | 'r' | '{' | '}' => 333,
        '"' => 355,
        '*' => 389,
        '^' => 469,
        'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' | 'J' => 500,
        '+' | '<' | '=' | '>' | '~' => 584,
        'F' | 'T' | 'Z' => 611,
        '&' | 'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' => 667,
        'C' | 'D' | 'H' | 'N' | 'R' | 'U' | 'w' => 722,
        'G' | 'O' | 'Q' => 778,
        'm' | 'M' => 833,
        '%' => 889,
        'W' => 944,
        '@' => 1015,
        // zero width and combining
        '\u{ad}'
        | '\u{300}'..='\u{36f}'
        | '\u{200b}'..='\u{200f}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}' => 0,
        // cjk and emoji
        '\u{1100}'..='\u{115f}'
        | '\u{2e80}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff00}'..='\u{ff60}'
        | '\u{1f000}'..='\u{3ffff}' => 1000,
        c if c.is_uppercase() => 690,
        _ => 556,
    };
    f32::from(units)
}

/// Where every character of a piece starts on the picture, and the end of the last one:
/// always one more than there are characters, and always going up.
pub(crate) fn cuts(t: &TextBox) -> Vec<f32> {
    let width = |c: char| if t.mono { 1. } else { letter_width(c) };
    let total: f32 = t.text.chars().map(width).sum();
    let scale = if total > 0. { t.w.max(0.) / total } else { 0. };
    let mut at = 0.;
    std::iter::once(t.x)
        .chain(t.text.chars().map(|c| {
            at += width(c);
            t.x + at * scale
        }))
        .collect()
}

/// The gap between two characters nearest to x.
fn char_at(t: &TextBox, x: f32) -> usize {
    cuts(t)
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - x).abs().total_cmp(&(*b - x).abs()))
        .map_or(0, |(i, _)| i)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A double click selects the word under the point, a triple click the whole piece
/// (a line or a cell). Not on a word: only the one character under it.
pub fn expand(texts: &[TextBox], x: f32, y: f32, clicks: usize) -> Option<(Spot, Spot)> {
    let (i, _) = hit(texts, x, y)?;
    let t = texts.get(i)?;
    let cs: Vec<char> = t.text.chars().collect();
    let last = cs.len().checked_sub(1)?;
    if clicks >= 3 {
        return Some(((i, 0), (i, cs.len())));
    }
    // the character under the mouse, not the gap nearest to it
    let at = cuts(t)
        .iter()
        .skip(1)
        .position(|end| x < *end)
        .unwrap_or(last)
        .min(last);
    if !cs.get(at).copied().is_some_and(is_word) {
        return Some(((i, at), (i, at + 1)));
    }
    let start = cs[..at]
        .iter()
        .rposition(|&c| !is_word(c))
        .map_or(0, |p| p + 1);
    let end = cs[at..]
        .iter()
        .position(|&c| !is_word(c))
        .map_or(cs.len(), |p| at + p);
    Some(((i, start), (i, end)))
}

/// The piece and character a point is on. Between pieces: the nearest piece on that
/// line, else the start of the next line, else the end of the text.
pub fn hit(texts: &[TextBox], x: f32, y: f32) -> Option<Spot> {
    if texts.is_empty() {
        return None;
    }
    // on a line: the pieces whose height covers y, the nearest in x
    let on_line = texts
        .iter()
        .enumerate()
        .filter(|(_, t)| y >= t.y && y <= t.y + t.h)
        .min_by(|(_, a), (_, b)| {
            let d = |t: &TextBox| {
                if x < t.x {
                    t.x - x
                } else if x > t.x + t.w {
                    x - t.x - t.w
                } else {
                    0.
                }
            };
            d(a).total_cmp(&d(b))
        });
    if let Some((i, t)) = on_line {
        return Some((i, char_at(t, x)));
    }
    // above everything or between lines: the first piece below
    if let Some(i) = texts.iter().position(|t| t.y > y) {
        return Some((i, 0));
    }
    let last = texts.len() - 1;
    Some((last, chars(&texts[last])))
}

/// The selected part of every piece between two spots, in reading order.
pub fn ranges(texts: &[TextBox], a: Spot, b: Spot) -> Vec<(usize, usize, usize)> {
    let (from, to) = if a <= b { (a, b) } else { (b, a) };
    // a kept selection can outlive the text it was made on (the mail is drawn again,
    // or an other one opens): no text, or less of it, gives nothing in stead of a crash
    let Some(last) = texts.len().checked_sub(1) else {
        return Vec::new();
    };
    (from.0..=to.0.min(last))
        .filter_map(|i| {
            let n = chars(texts.get(i)?);
            let s = if i == from.0 { from.1.min(n) } else { 0 };
            let e = if i == to.0 { to.1.min(n) } else { n };
            (e > s).then_some((i, s, e))
        })
        .collect()
}

/// The text of a selection: a new line where the next piece starts lower on the page.
pub fn text_of(texts: &[TextBox], sel: &[(usize, usize, usize)]) -> String {
    let mut out = String::new();
    let mut last: Option<&TextBox> = None;
    for &(i, s, e) in sel {
        let t = &texts[i];
        if let Some(p) = last {
            match join(p, t) {
                Join::Line { empty } => {
                    out.push('\n');
                    if empty {
                        out.push('\n');
                    }
                }
                Join::Cell if !out.ends_with(' ') && !t.text.starts_with(' ') => out.push('\t'),
                Join::Space if !out.ends_with(' ') && !t.text.starts_with(' ') => out.push(' '),
                _ => {}
            }
        }
        out.extend(t.text.chars().skip(s).take(e - s));
        last = Some(t);
    }
    out.trim_end().to_owned()
}

/// How a piece follows the one before it.
#[derive(Debug, PartialEq)]
enum Join {
    /// a next line, `empty`: with a empty line between (a paragraph)
    Line { empty: bool },
    /// further on the same line with room between: a other cell of a table
    Cell,
    /// a bit further on the same line (a other word)
    Space,
    /// right after it, a other style in the same word or sentence (a bold part)
    Glued,
}

fn join(p: &TextBox, t: &TextBox) -> Join {
    if t.y >= p.y + p.h * 0.5 {
        // the next line starts about one line lower, more room is a empty line
        return Join::Line { empty: t.y - (p.y + p.h) > p.h * 0.6 };
    }
    let gap = t.x - (p.x + p.w);
    if gap > p.h * 0.8 {
        Join::Cell
    } else if gap > 1.5 {
        Join::Space
    } else {
        Join::Glued
    }
}

/// The selection as html, for a paste in a new mail: a paragraph per line with its
/// indent, bold and italic like it was drawn, and the empty lines between.
pub fn html_of(texts: &[TextBox], sel: &[(usize, usize, usize)]) -> String {
    let left = sel
        .iter()
        .map(|&(i, _, _)| texts[i].x)
        .fold(f32::INFINITY, f32::min);
    let mut out = String::new();
    let mut line = String::new();
    let mut line_x = left;
    let mut last: Option<&TextBox> = None;
    for &(i, s, e) in sel {
        let t = &texts[i];
        let part: String = t.text.chars().skip(s).take(e - s).collect();
        match last.map(|p| (p, join(p, t))) {
            Some((_, Join::Line { empty })) => {
                close_line(&mut out, &mut line, line_x - left);
                if empty {
                    out.push_str("<p style=\"margin:0\"><br></p>");
                }
                line_x = t.x;
            }
            Some((_, Join::Cell)) => line.push_str("&nbsp;&nbsp;&nbsp;&nbsp;"),
            Some((_, Join::Space)) if !line.ends_with(' ') && !part.starts_with(' ') => line.push(' '),
            None => line_x = t.x,
            _ => {}
        }
        let mut piece = escape(&part);
        if t.italic {
            piece = format!("<i>{piece}</i>");
        }
        if t.bold {
            piece = format!("<b>{piece}</b>");
        }
        line.push_str(&piece);
        last = Some(t);
    }
    close_line(&mut out, &mut line, line_x - left);
    out
}

/// A line of the copy as a paragraph, the indent capped so a odd layout stays readable
fn close_line(out: &mut String, line: &mut String, indent: f32) {
    if line.trim().is_empty() {
        line.clear();
        return;
    }
    let px = indent.clamp(0., 200.).round();
    out.push_str(&format!("<p style=\"margin:0;margin-left:{px}px\">{line}</p>"));
    line.clear();
}

fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

/// The box to light up for a selected part of a piece.
pub fn highlight(t: &TextBox, s: usize, e: usize) -> (f32, f32, f32, f32) {
    let c = cuts(t);
    let end = c.len() - 1;
    let (x0, x1) = (c[s.min(end)], c[e.min(end)]);
    (x0, t.y, (x1 - x0).max(1.), t.h)
}

/// The selection layer over a drawn mail: works out the selection while the picture
/// is drawn (from window points, against where the picture is right then) and paints
/// the light behind the selected text. `out` gets the selection, for copy.
pub fn layer(
    texts: std::sync::Arc<Vec<TextBox>>,
    pts: Option<(gpui::Point<gpui::Pixels>, gpui::Point<gpui::Pixels>)>,
    fixed: Option<(Spot, Spot)>,
    out: std::rc::Rc<std::cell::Cell<Option<(Spot, Spot)>>>,
    clicks: usize,
) -> impl gpui::IntoElement {
    use gpui::Styled as _;
    let paint_texts = texts.clone();
    let for_paint: std::rc::Rc<std::cell::Cell<Option<(Spot, Spot)>>> = Default::default();
    let sel_paint = for_paint.clone();
    gpui::canvas(
        move |b, _, _| {
            let local = |p: gpui::Point<gpui::Pixels>| {
                (f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y))
            };
            let sel = match pts {
                // a double or triple click that did not move: the word or the line
                Some((start, end)) if clicks >= 2 && start == end => {
                    let (sx, sy) = local(start);
                    expand(&texts, sx, sy, clicks)
                }
                Some((start, end)) => {
                    let (sx, sy) = local(start);
                    let (ex, ey) = local(end);
                    hit(&texts, sx, sy).zip(hit(&texts, ex, ey))
                }
                None => fixed,
            };
            out.set(sel);
            for_paint.set(sel);
        },
        move |b, _, window, _| {
            let Some((a, c)) = sel_paint.get() else {
                return;
            };
            for (i, s, e) in ranges(&paint_texts, a, c) {
                let (x, y, bw, bh) = highlight(&paint_texts[i], s, e);
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(
                        gpui::point(b.origin.x + gpui::px(x), b.origin.y + gpui::px(y)),
                        gpui::size(gpui::px(bw), gpui::px(bh)),
                    ),
                    gpui::hsla(0.58, 0.9, 0.55, 0.32),
                ));
            }
        },
    )
    // top and left too: an absolute box without them lands under the mail (its place
    // in the flow), every press missed the text and nothing lit up
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// All text of a drawn mail as one selection.
pub fn all(texts: &[TextBox]) -> Option<(Spot, Spot)> {
    let last = texts.len().checked_sub(1)?;
    Some(((0, 0), (last, texts[last].text.chars().count())))
}

/// The selection covers all text, from either side.
fn is_all(texts: &[TextBox], a: Spot, b: Spot) -> bool {
    let (from, to) = if a <= b { (a, b) } else { (b, a) };
    all(texts) == Some((from, to))
}

impl crate::state::Shell {
    /// shared, no copy of up to 20000 text pieces at each Ctrl+C or Ctrl+A
    fn drawn_text(&self) -> Option<std::sync::Arc<Vec<TextBox>>> {
        self.mail_view.current().map(|d| d.texts.clone())
    }

    /// The selected text of the drawn mail, none when nothing is selected. Borrowed,
    /// it runs at each right click and a big mail has a lot of text boxes.
    pub(crate) fn selected_mail_text(&self) -> Option<String> {
        let (a, b) = self.mail_sel_cell.get().or(self.mail_sel)?;
        let drawn = self.mail_view.current()?;
        let texts: &[TextBox] = &drawn.texts;
        let text = text_of(texts, &ranges(texts, a, b));
        (!text.trim().is_empty()).then_some(text)
    }

    /// Ctrl+C on the mail: the selection, or nothing when there is none.
    pub fn copy_mail_text(&mut self, cx: &mut gpui::Context<Self>) {
        let sel = self.mail_sel_cell.get().or(self.mail_sel);
        let (Some(texts), Some((a, b))) = (self.drawn_text(), sel) else {
            return;
        };
        let text = text_of(&texts, &ranges(&texts, a, b));
        if !text.is_empty() {
            // the whole mail: its html goes along, a paste in a new mail keeps the look.
            // A part: html made of the drawn text, so bold, indent and empty lines stay
            let whole = is_all(&texts, a, b);
            let html = self
                .body
                .as_ref()
                .and_then(|m| m.html.as_deref())
                .filter(|_| whole)
                .map(mail::sanitize::sanitize)
                .unwrap_or_else(|| html_of(&texts, &ranges(&texts, a, b)));
            let item = crate::clip::rich_item(text, &html);
            cx.write_to_clipboard(item);
            self.notice = Some(tr!("Copied").into());
            cx.notify();
        }
    }

    /// Copy on a link with nothing selected: the real target, safe links unwrapped
    pub fn copy_mail_link(&mut self, url: &str, cx: &mut gpui::Context<Self>) {
        let (real, _) = super::link_unwrap::unwrap(url);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(real));
        self.notice = Some(tr!("Link copied").into());
        cx.notify();
    }

    /// Ctrl+A: after a click in the list all shown mails, like outlook, else all text of
    /// the open mail (also when there is no drawn mail to take text from).
    pub fn select_all_mail_text(&mut self, cx: &mut gpui::Context<Self>) {
        let texts = self.drawn_text().filter(|t| !t.is_empty());
        let Some(texts) = texts.filter(|_| !self.keys_on_list) else {
            let ids: Vec<String> = self
                .visible_messages()
                .iter()
                .map(|m| m.id.clone())
                .collect();
            if !ids.is_empty() {
                self.selection.extend(ids);
                cx.notify();
            }
            return;
        };
        let last = texts.len() - 1;
        self.mail_pts = None;
        self.mail_sel = Some(((0, 0), (last, texts[last].text.chars().count())));
        self.mail_dragged = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tb(x: f32, y: f32, w: f32, text: &str) -> TextBox {
        TextBox {
            x,
            y,
            w,
            h: 10.,
            text: text.into(),
            ..TextBox::default()
        }
    }

    #[test]
    fn a_double_click_takes_the_word_and_a_triple_click_the_line() {
        // 11 chars over 110 px: 10 px a char, "world" is chars 6 to 11
        let t = vec![tb(0., 0., 110., "Hello world")];
        assert_eq!(expand(&t, 75., 5., 2), Some(((0, 6), (0, 11))));
        assert_eq!(expand(&t, 2., 5., 2), Some(((0, 0), (0, 5))));
        // on the space: only that one
        assert_eq!(expand(&t, 55., 5., 2), Some(((0, 5), (0, 6))));
        assert_eq!(expand(&t, 75., 5., 3), Some(((0, 0), (0, 11))));
        // past the end, no text, empty piece: no panic
        assert_eq!(expand(&t, 500., 5., 2), Some(((0, 6), (0, 11))));
        assert_eq!(expand(&[], 5., 5., 2), None);
        assert_eq!(expand(&[tb(0., 0., 0., "")], 0., 5., 2), None);
    }

    #[test]
    fn the_light_falls_on_the_word() {
        // the line of a real mail, as Arial draws it at 15 px: the word is at 74.5-202
        let line = "Message: \"nndw08789app229\" has been up for \"476.0\" seconds, so it rebooted in the last";
        let t = tb(0., 0., 596., line);
        let ((i, s), (_, e)) = expand(std::slice::from_ref(&t), 100., 5., 2).unwrap();
        let word: String = line.chars().skip(s).take(e - s).collect();
        assert_eq!((i, word.as_str()), (0, "nndw08789app229"));
        let (x, _, w, _) = highlight(&t, s, e);
        assert!(
            (x - 74.5).abs() < 2. && (x + w - 202.).abs() < 2.,
            "{x} {w}"
        );
        // a code font stays evenly cut
        let code = TextBox {
            mono: true,
            ..tb(0., 0., 60., "il mWw")
        };
        assert_eq!(cuts(&code), vec![0., 10., 20., 30., 40., 50., 60.]);
        // odd sizes: no panic
        assert_eq!(
            highlight(&tb(5., 0., 0., "\u{200b}"), 0, 9),
            (5., 0., 1., 10.)
        );
    }

    #[test]
    fn a_kept_selection_on_text_that_is_gone_gives_nothing() {
        // the crash of 2 dec: a selection still there while the mail had no text yet
        assert!(ranges(&[], (0, 0), (0, 5)).is_empty());
        assert!(ranges(&[], (3, 1), (7, 2)).is_empty());
        // less text than before: only what is still there
        let t = vec![tb(0., 0., 100., "Hello")];
        assert_eq!(ranges(&t, (0, 1), (4, 2)), vec![(0, 1, 5)]);
        assert!(ranges(&t, (2, 0), (4, 2)).is_empty());
    }

    #[test]
    fn a_drag_over_two_lines_copies_both() {
        let t = vec![tb(0., 0., 100., "Hello there"), tb(0., 12., 50., "world")];
        let a = hit(&t, 52., 5.).unwrap();
        let b = hit(&t, 50., 25.).unwrap();
        let sel = ranges(&t, a, b);
        assert_eq!(text_of(&t, &sel), "there\nworld");
        // backwards gives the same
        assert_eq!(text_of(&t, &ranges(&t, b, a)), "there\nworld");
    }

    #[test]
    fn select_all_and_cells_on_one_line() {
        let t = vec![
            tb(0., 0., 40., "Name"),
            tb(60., 0., 40., "Value"),
            tb(0., 12., 40., "End"),
        ];
        let all = ranges(&t, (0, 0), (2, 3));
        assert_eq!(text_of(&t, &all), "Name\tValue\nEnd");
    }

    #[test]
    fn a_part_keeps_bold_indent_and_empty_lines() {
        let bold = |x, y, w, s| TextBox { bold: true, ..tb(x, y, w, s) };
        let t = vec![
            tb(0., 0., 60., "Can you <open>"),
            // a empty line between: one line of room
            tb(0., 22., 60., "Includes:"),
            tb(40., 34., 60., "MS Office"),
            bold(0., 56., 30., "Ask"),
            tb(31., 56., 40., " the customer"),
        ];
        let sel = ranges(&t, (0, 0), (4, 13));
        assert_eq!(
            text_of(&t, &sel),
            "Can you <open>\n\nIncludes:\nMS Office\n\nAsk the customer"
        );
        let h = html_of(&t, &sel);
        assert_eq!(
            h,
            "<p style=\"margin:0;margin-left:0px\">Can you &lt;open&gt;</p>\
             <p style=\"margin:0\"><br></p>\
             <p style=\"margin:0;margin-left:0px\">Includes:</p>\
             <p style=\"margin:0;margin-left:40px\">MS Office</p>\
             <p style=\"margin:0\"><br></p>\
             <p style=\"margin:0;margin-left:0px\"><b>Ask</b> the customer</p>"
        );
        // what the editor makes of it: bold and the indent stay
        let d = richtext::from_html(&h);
        assert!(d.blocks.iter().any(|b| b.indent == 1));
    }

    #[test]
    fn whole_mail_either_way() {
        let t = vec![tb(0., 0., 40., "ab"), tb(0., 20., 40., "cde")];
        assert!(is_all(&t, (0, 0), (1, 3)));
        assert!(is_all(&t, (1, 3), (0, 0)));
        assert!(!is_all(&t, (0, 1), (1, 3)));
        assert!(!is_all(&[], (0, 0), (0, 0)));
    }

    #[test]
    fn points_outside_the_text_still_land() {
        let t = vec![tb(10., 10., 40., "abcd")];
        assert_eq!(hit(&t, 0., 0.), Some((0, 0)));
        assert_eq!(hit(&t, 500., 500.), Some((0, 4)));
        assert_eq!(hit(&[], 1., 1.), None);
    }
}
