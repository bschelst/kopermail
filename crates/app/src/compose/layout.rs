// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Improve layout" in the AI panel. The own text goes out as simple html with a token
//! for each picture, the answer comes back through the safe html importer, the pictures
//! go back in their place with their own cid. The words must stay the same, else the
//! panel warns.

use std::collections::HashSet;

use richtext::{Block, Border, Doc, IMAGE_CHAR, ImageFx, Kind, Pos, Run, SCALES, Style};

use super::picture_bar::SWATCHES;

/// stand-ins for the tokens while the answer goes through the importer, private use
/// chars that are taken out of the answer first
const MARK_OPEN: char = '\u{E000}';
const MARK_CLOSE: char = '\u{E001}';
/// a token is short, longer means its no token
const MAX_TOKEN: usize = 300;
/// the html we send at most, a whole long mail is to much for one question
pub(crate) const MAX_HTML: usize = 60_000;

/// One picture of the part, in the order of the text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PicRef {
    pub cid: String,
    pub fx: Option<ImageFx>,
}

/// What goes out: the html, the pictures in it and the links it had.
pub(crate) struct Outgoing {
    pub html: String,
    pub pics: Vec<PicRef>,
    pub links: HashSet<String>,
}

/// The answer read back.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    pub doc: Doc,
    /// pictures that were not in the answer, now at the end
    pub missing: usize,
    /// the words differ, the panel warns
    pub text_changed: bool,
    /// markdown for the panel
    pub preview: String,
}

/// The own text without a selection: from the top until the quoted mail, without the
/// empty lines above that quote.
pub(crate) fn own_range(doc: &Doc) -> Option<(Pos, Pos)> {
    let quote = doc
        .blocks
        .iter()
        .position(|b| super::checks::quote_line(&b.text()))
        .unwrap_or(doc.blocks.len());
    let last = doc.blocks[..quote]
        .iter()
        .rposition(|b| !b.text().trim().is_empty())?;
    Some((Pos::new(0, 0), Pos::new(last, doc.blocks[last].len())))
}

/// A copy of `a..b` as its own doc, blocks keep their kind.
pub(crate) fn slice(doc: &Doc, a: Pos, b: Pos) -> Doc {
    let (a, b) = richtext::order(doc.clamp(a), doc.clamp(b));
    let mut part = Doc {
        blocks: doc.blocks[a.block..=b.block].to_vec(),
    };
    let last = part.blocks.len() - 1;
    let end = part.end();
    part.delete(Pos::new(last, b.offset), end);
    part.delete(Pos::new(0, 0), Pos::new(0, a.offset));
    part
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn colour_name(c: u32) -> String {
    SWATCHES
        .iter()
        .find(|(v, _)| *v == c)
        .map(|(_, n)| n.to_ascii_lowercase())
        .unwrap_or_else(|| format!("#{c:06x}"))
}

/// "thin grey border, shadow", "none" for a plain one
fn effects(fx: Option<&ImageFx>) -> String {
    let Some(fx) = fx.filter(|f| f.draws()) else {
        return "none".into();
    };
    let mut out = Vec::new();
    match fx.border {
        Border::None => {}
        Border::Thin => out.push(format!("thin {} border", colour_name(fx.border_color))),
        Border::Thick => out.push(format!("thick {} border", colour_name(fx.border_color))),
    }
    if fx.shadow {
        out.push("shadow".into());
    }
    if fx.bevel {
        out.push("3d".into());
    }
    if fx.rounded {
        out.push("rounded".into());
    }
    out.join(", ")
}

fn run_html(r: &Run, n: usize, size: &dyn Fn(&str) -> Option<(u32, u32)>) -> String {
    if let Some(cid) = &r.style.image {
        let fx = r.style.image_fx.as_ref();
        let px = size(cid)
            .map(|(w, h)| format!("{w}x{h} px, "))
            .unwrap_or_default();
        let now = fx.map_or(100, |f| f.scale);
        return format!("[[picture {n}: {px}now {now}%, effects: {}]]", effects(fx));
    }
    let s = &r.style;
    let mut h = esc(&r.text);
    for (on, tag) in [(s.strike, "s"), (s.underline, "u"), (s.italic, "i"), (s.bold, "b")] {
        if on {
            h = format!("<{tag}>{h}</{tag}>");
        }
    }
    if let Some(url) = &s.link {
        h = format!("<a href=\"{}\">{h}</a>", esc(url));
    }
    h
}

/// The part as simple html: headings, paragraphs, lists, b/i/u/s and links. Colours,
/// fonts and sizes stay out, a picture is a numbered token.
pub(crate) fn outgoing(part: &Doc, size: &dyn Fn(&str) -> Option<(u32, u32)>) -> Outgoing {
    let mut html = String::new();
    let mut pics = Vec::new();
    let mut links = HashSet::new();
    let mut list: Option<Kind> = None;
    let mut cell: Option<richtext::Cell> = None;
    for b in &part.blocks {
        if b.cell != cell {
            // a list ends at a cell border
            match list.take() {
                Some(Kind::Bullet) => html.push_str("</ul>\n"),
                Some(_) => html.push_str("</ol>\n"),
                None => {}
            }
            html.push_str(&cell_change(cell, b.cell));
            cell = b.cell;
        }
        let want = matches!(b.kind, Kind::Bullet | Kind::Numbered).then_some(b.kind);
        if list != want {
            match list {
                Some(Kind::Bullet) => html.push_str("</ul>\n"),
                Some(_) => html.push_str("</ol>\n"),
                None => {}
            }
            match want {
                Some(Kind::Bullet) => html.push_str("<ul>\n"),
                Some(_) => html.push_str("<ol>\n"),
                None => {}
            }
            list = want;
        }
        let mut inner = String::new();
        for r in &b.runs {
            if let Some(cid) = &r.style.image {
                pics.push(PicRef {
                    cid: cid.clone(),
                    fx: r.style.image_fx,
                });
            }
            if let Some(l) = &r.style.link {
                links.insert(l.clone());
            }
            inner.push_str(&run_html(r, pics.len(), size));
        }
        if inner.is_empty() {
            inner.push_str("<br>");
        }
        let tag = match b.kind {
            Kind::Heading(n) => format!("h{}", n.clamp(1, 3)),
            Kind::Quote => "blockquote".into(),
            Kind::Bullet | Kind::Numbered => "li".into(),
            Kind::Paragraph => "p".into(),
        };
        html.push_str(&format!("<{tag}>{inner}</{tag}>\n"));
    }
    match list {
        Some(Kind::Bullet) => html.push_str("</ul>\n"),
        Some(_) => html.push_str("</ol>\n"),
        None => {}
    }
    html.push_str(&cell_change(cell, None));
    Outgoing { html, pics, links }
}

/// The tags between two blocks in or out of table cells.
fn cell_change(from: Option<richtext::Cell>, to: Option<richtext::Cell>) -> String {
    match (from, to) {
        (None, None) => String::new(),
        (None, Some(_)) => "<table>\n<tr><td>".into(),
        (Some(_), None) => "</td></tr>\n</table>\n".into(),
        (Some(a), Some(b)) if a.table != b.table => "</td></tr>\n</table>\n<table>\n<tr><td>".into(),
        (Some(a), Some(b)) if a.row != b.row => "</td></tr>\n<tr><td>".into(),
        (Some(a), Some(b)) if a == b => String::new(),
        _ => "</td><td>".into(),
    }
}

/// The rules for the helper, the html follows after a line.
pub(crate) const RULES: &str = "Improve the layout of this mail text. It is HTML.\n\
Change ONLY the layout: headings (h1 to h3), bold or italic for the key points, bullet or \
numbered lists, a table for data that is a table, paragraph breaks.\n\
Do NOT add, drop or change any word. Only the markers that a list needs (like '-' or '1.') \
may go.\n\
Each picture is a token like [[picture 1: ...]]. Keep every token exactly once, in its place.\n\
You may suggest a format per picture by writing its token as\n\
[[picture N | border=none|thin|thick, color=grey|black|accent|blue, shadow=yes|no, \
3d=yes|no, rounded=yes|no, size=25|50|75|100]]\n\
with one value per setting, and leave out what should stay. Keep the token as it was for no \
change.\n\
Answer with the HTML only: no explanation, no markdown, no styles, no scripts, no images.";

pub(crate) fn prompt(html: &str) -> String {
    format!("{RULES}\n\n---\n{html}")
}

/// A format suggestion for one picture, None is unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FxHint {
    pub border: Option<Border>,
    pub color: Option<u32>,
    pub shadow: Option<bool>,
    pub bevel: Option<bool>,
    pub rounded: Option<bool>,
    pub scale: Option<u8>,
}

fn yes_no(v: &str) -> Option<bool> {
    match v {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

impl FxHint {
    /// `border=thin, shadow=yes`: only known keys with known values count.
    pub(crate) fn parse(s: &str) -> Self {
        let mut h = Self::default();
        for pair in s.split([',', ';']) {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim().to_ascii_lowercase();
            match k.as_str() {
                "border" => {
                    h.border = match v.as_str() {
                        "none" => Some(Border::None),
                        "thin" => Some(Border::Thin),
                        "thick" => Some(Border::Thick),
                        _ => None,
                    }
                }
                "color" | "colour" => {
                    h.color = SWATCHES
                        .iter()
                        .find(|(_, n)| n.eq_ignore_ascii_case(&v))
                        .map(|(c, _)| *c)
                }
                "shadow" => h.shadow = yes_no(&v),
                "3d" => h.bevel = yes_no(&v),
                "rounded" => h.rounded = yes_no(&v),
                "size" => {
                    h.scale = v
                        .trim_end_matches('%')
                        .parse::<u8>()
                        .ok()
                        .filter(|n| SCALES.contains(n))
                }
                _ => {}
            }
        }
        h
    }

    /// The picture's format with this on top, a plain result is None.
    pub(crate) fn apply(&self, fx: Option<ImageFx>) -> Option<ImageFx> {
        let mut f = fx.unwrap_or_default();
        if let Some(b) = self.border {
            f.border = b;
        }
        if let Some(c) = self.color {
            f.border_color = c;
        }
        if let Some(v) = self.shadow {
            f.shadow = v;
        }
        if let Some(v) = self.bevel {
            f.bevel = v;
        }
        if let Some(v) = self.rounded {
            f.rounded = v;
        }
        if let Some(v) = self.scale {
            f.scale = v;
        }
        (!f.is_plain()).then_some(f)
    }
}

/// `[[picture 3]]`, `[[picture 3: what we sent]]` or `[[picture 3 | border=thin]]` at
/// the start of `s`: its length, number and hint. Anything else is no token.
fn token_at(s: &str) -> Option<(usize, usize, FxHint)> {
    let body = s.strip_prefix("[[")?;
    let mut lim = MAX_TOKEN.min(body.len());
    while !body.is_char_boundary(lim) {
        lim -= 1;
    }
    let end = body[..lim].find("]]")?;
    let inner = &body[..end];
    if inner.contains(['[', ']']) {
        return None;
    }
    let rest = inner.trim_start();
    let word = rest.get(..7)?;
    if !word.eq_ignore_ascii_case("picture") {
        return None;
    }
    let rest = rest[7..].trim_start();
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let n: usize = rest[..digits].parse().ok()?;
    let tail = rest[digits..].trim();
    let hint = if tail.is_empty() || tail.starts_with(':') {
        FxHint::default()
    } else {
        FxHint::parse(tail.strip_prefix('|')?)
    };
    Some((2 + end + 2, n, hint))
}

/// The tokens out of the answer: each picture once as a marker, the hints per picture.
/// A second token of the same picture or an unknown number goes.
fn take_tokens(answer: &str, count: usize) -> (String, Vec<FxHint>) {
    let mut out = String::with_capacity(answer.len());
    let mut hints = vec![FxHint::default(); count];
    let mut seen = vec![false; count];
    let mut rest = answer;
    while let Some(i) = rest.find("[[") {
        out.push_str(&rest[..i]);
        let at = &rest[i..];
        match token_at(at) {
            Some((len, n, hint)) => {
                if (1..=count).contains(&n) && !seen[n - 1] {
                    seen[n - 1] = true;
                    hints[n - 1] = hint;
                    out.push(MARK_OPEN);
                    out.push_str(&n.to_string());
                    out.push(MARK_CLOSE);
                }
                rest = &at[len..];
            }
            None => {
                out.push_str("[[");
                rest = &at[2..];
            }
        }
    }
    out.push_str(rest);
    (out, hints)
}

/// A fence round the answer (```html ... ```) goes, some helpers add one anyway.
fn unfence(a: &str) -> &str {
    let t = a.trim();
    let Some(body) = t.strip_prefix("```") else {
        return t;
    };
    let body = body.split_once('\n').map_or("", |(_, b)| b);
    body.trim_end().strip_suffix("```").unwrap_or(body).trim()
}

fn image_run(p: &PicRef, fx: Option<ImageFx>) -> Run {
    Run {
        text: IMAGE_CHAR.to_string(),
        style: Style {
            image: Some(p.cid.clone()),
            image_fx: fx,
            ..Style::default()
        },
    }
}

/// Runs of one block with the markers turned into the pictures.
fn place(runs: Vec<Run>, pics: &[PicRef], fxs: &[Option<ImageFx>], put: &mut [bool]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let text_run = |out: &mut Vec<Run>, t: &str, style: &Style| {
        let t: String = t.chars().filter(|c| *c != MARK_OPEN && *c != MARK_CLOSE).collect();
        if t.is_empty() {
            return;
        }
        match out.last_mut() {
            Some(l) if l.style == *style && l.style.image.is_none() => l.text.push_str(&t),
            _ => out.push(Run {
                text: t,
                style: style.clone(),
            }),
        }
    };
    for r in runs {
        let mut t = r.text.as_str();
        while let Some(i) = t.find(MARK_OPEN) {
            text_run(&mut out, &t[..i], &r.style);
            let after = &t[i + MARK_OPEN.len_utf8()..];
            let hit = after.find(MARK_CLOSE).and_then(|j| {
                let n: usize = after[..j].parse().ok()?;
                ((1..=pics.len()).contains(&n) && !put[n - 1]).then_some((j, n))
            });
            match hit {
                Some((j, n)) => {
                    put[n - 1] = true;
                    out.push(image_run(&pics[n - 1], fxs[n - 1]));
                    t = &after[j + MARK_CLOSE.len_utf8()..];
                }
                None => t = after,
            }
        }
        text_run(&mut out, t, &r.style);
    }
    out
}

/// The answer as a doc: through the safe importer, only the layout styles stay, links
/// only when the text had them, every picture back with its own cid.
pub(crate) fn read_answer(answer: &str, out: &Outgoing, before: &str) -> Layout {
    let clean: String = unfence(answer)
        .chars()
        .filter(|c| *c != MARK_OPEN && *c != MARK_CLOSE)
        .collect();
    let (marked, hints) = take_tokens(&clean, out.pics.len());
    let mut doc = richtext::from_html(&marked);
    let fxs: Vec<Option<ImageFx>> = out
        .pics
        .iter()
        .zip(&hints)
        .map(|(p, h)| h.apply(p.fx))
        .collect();
    let mut put = vec![false; out.pics.len()];
    for b in &mut doc.blocks {
        let runs = std::mem::take(&mut b.runs)
            .into_iter()
            // a picture of the answer itself never comes in, only ours
            .filter(|r| r.style.image.is_none())
            .map(|mut r| {
                let s = &mut r.style;
                s.color = None;
                s.highlight = None;
                s.font = None;
                s.size = None;
                if s.link.as_ref().is_some_and(|l| !out.links.contains(l)) {
                    s.link = None;
                }
                r
            })
            .collect();
        b.runs = place(runs, &out.pics, &fxs, &mut put);
    }
    // never lose a picture: what the answer dropped goes at the end
    let mut missing = 0;
    for (i, p) in out.pics.iter().enumerate() {
        if !put[i] {
            missing += 1;
            doc.blocks.push(Block {
                runs: vec![image_run(p, p.fx)],
                ..Block::default()
            });
        }
    }
    if doc.blocks.is_empty() {
        doc = Doc::new();
    }
    let text_changed = words_changed(before, &doc.flat_text());
    let preview = preview_md(&doc, &out.pics);
    Layout {
        doc,
        missing,
        text_changed,
        preview,
    }
}

/// "-", "*", "1.", "a)" and the like: what a list adds or takes away.
fn list_marker(w: &str) -> bool {
    if w.chars().all(|c| !c.is_alphanumeric()) {
        return true;
    }
    let Some(body) = w.strip_suffix(['.', ')']) else {
        return false;
    };
    (!body.is_empty() && body.len() <= 3 && body.chars().all(|c| c.is_ascii_digit()))
        || (body.len() == 1 && body.chars().all(|c| c.is_ascii_alphabetic()))
}

/// The words of a text, lower case, without punctuation round them and list markers.
fn words(t: &str) -> Vec<String> {
    t.split(|c: char| c.is_whitespace() || c == IMAGE_CHAR)
        .filter(|w| !list_marker(w))
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// More words changed than a small slack (one in fifty).
pub(crate) fn words_changed(before: &str, after: &str) -> bool {
    let (a, b) = (words(before), words(after));
    if a == b {
        return false;
    }
    let slack = a.len().max(b.len()) / 50;
    // a very long text: no slack, the edit distance would cost to much
    if a.len() > 6000 || b.len() > 6000 {
        return true;
    }
    edit_distance(&a, &b) > slack
}

fn edit_distance(a: &[String], b: &[String]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(x != y);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn md_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '~' | '|' | '!') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

fn md_run(r: &Run, pics: &[PicRef]) -> String {
    if let Some(cid) = &r.style.image {
        let n = pics.iter().position(|p| &p.cid == cid).map_or(0, |i| i + 1);
        let fx = r.style.image_fx;
        let size = fx.map_or(100, |f| f.scale);
        return format!(" *(picture {n}, {size}%, {})* ", effects(fx.as_ref()));
    }
    let core = r.text.trim();
    if core.is_empty() {
        return r.text.clone();
    }
    let lead = &r.text[..r.text.len() - r.text.trim_start().len()];
    let trail = &r.text[r.text.trim_end().len()..];
    let mut m = md_escape(core);
    if r.style.strike {
        m = format!("~~{m}~~");
    }
    if r.style.italic {
        m = format!("*{m}*");
    }
    if r.style.bold {
        m = format!("**{m}**");
    }
    format!("{lead}{m}{trail}")
}

/// The doc as markdown for the answer view of the panel; links are only text there.
pub(crate) fn preview_md(doc: &Doc, pics: &[PicRef]) -> String {
    let mut out = String::new();
    let mut prev_list = false;
    for b in &doc.blocks {
        let text: String = b.runs.iter().map(|r| md_run(r, pics)).collect();
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let pad = "  ".repeat(usize::from(b.indent.min(4)));
        let (line, list) = match b.kind {
            Kind::Heading(n) => (format!("{} {text}", "#".repeat(usize::from(n.clamp(1, 3)))), false),
            Kind::Quote => (format!("> {text}"), false),
            Kind::Bullet => (format!("{pad}- {text}"), true),
            Kind::Numbered => (format!("{pad}1. {text}"), true),
            Kind::Paragraph => (text.to_owned(), false),
        };
        if !out.is_empty() {
            out.push_str(if list && prev_list { "\n" } else { "\n\n" });
        }
        out.push_str(&line);
        prev_list = list;
    }
    out
}

/// The canned answer of --demo-open=compose-layout, it fits the demo text.
pub(crate) const DEMO_ANSWER: &str = "<h2>Planning for the move</h2>\
<p>Hi team,</p>\
<p>Next week we move to the new office. Please read this before Friday.</p>\
<h3>What you need to do</h3>\
<ul><li>pack your desk on <b>Thursday</b></li>\
<li>label every box with your name</li>\
<li>take your laptop home</li></ul>\
<h3>The new office</h3>\
<p>[[picture 1 | border=thin, color=accent, shadow=yes, rounded=yes, size=50]]</p>\
<p>It is on the second floor, next to the station.</p>\
<p>Thanks, Sam</p>";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_goes_to_the_helper_and_comes_back_as_a_table() {
        let mut d = Doc::from_text("Prices");
        let at = d.insert_table(d.end(), 2, 2).unwrap();
        for (i, t) in ["Item", "Cost", "Tea", "3"].iter().enumerate() {
            d.insert(Pos::new(at.block + i, 0), t, &Style::default());
        }
        let out = outgoing(&d, &|_| None);
        assert!(out.html.contains("<table>\n<tr><td><p>Item</p>\n</td><td><p>Cost</p>\n</td></tr>"), "{}", out.html);
        assert!(out.html.contains("</td></tr>\n</table>"), "{}", out.html);
        // the answer has a bare table: it comes in as a grid
        let back = read_answer(
            "<h2>Prices</h2><table><tr><th>Item</th><th>Cost</th></tr><tr><td>Tea</td><td>3</td></tr></table>",
            &out,
            &d.flat_text(),
        );
        let cells: Vec<_> = back.doc.blocks.iter().filter(|b| b.cell.is_some()).map(|b| b.text()).collect();
        assert_eq!(cells, ["Item", "Cost", "Tea", "3"]);
        assert!(!back.text_changed);
    }

    fn pic_doc() -> Doc {
        richtext::from_html(
            "<div>Hello there</div><div><img src=\"cid:a@x\"></div>\
             <div>and more <a href=\"https://ok.example\">here</a></div>\
             <div><img src=\"cid:b@x\" data-kfx=\"s\"></div>",
        )
    }

    fn cids(d: &Doc) -> Vec<String> {
        d.blocks
            .iter()
            .flat_map(|b| &b.runs)
            .filter_map(|r| r.style.image.clone())
            .collect()
    }

    fn size(_: &str) -> Option<(u32, u32)> {
        Some((800, 600))
    }

    #[test]
    fn placeholders_go_out_and_come_back() {
        let d = pic_doc();
        let out = outgoing(&d, &size);
        assert_eq!(out.pics.len(), 2);
        assert!(out.html.contains("[[picture 1: 800x600 px, now 100%, effects: none]]"));
        assert!(out.html.contains("[[picture 2: 800x600 px, now 100%, effects: shadow]]"));
        assert!(!out.html.contains("cid:"));
        // the helper keeps the html as it was: same text, same pictures in place
        let back = read_answer(&out.html, &out, &d.flat_text());
        assert_eq!(cids(&back.doc), vec!["a@x", "b@x"]);
        assert_eq!(back.doc.flat_text(), d.flat_text());
        assert_eq!(back.missing, 0);
        assert!(!back.text_changed);
        // the shadow of the second picture is still there
        let fx: Vec<_> = back
            .doc
            .blocks
            .iter()
            .flat_map(|b| &b.runs)
            .filter(|r| r.style.image.is_some())
            .map(|r| r.style.image_fx)
            .collect();
        assert_eq!(fx[0], None);
        assert!(fx[1].is_some_and(|f| f.shadow));
        // and the link the text had stays
        assert!(
            back.doc
                .blocks
                .iter()
                .flat_map(|b| &b.runs)
                .any(|r| r.style.link.as_deref() == Some("https://ok.example"))
        );
    }

    #[test]
    fn a_missing_or_double_token_keeps_every_picture() {
        let d = pic_doc();
        let out = outgoing(&d, &size);
        let answer = "<h1>Hello there</h1><p>[[picture 1]] [[picture 1]] [[picture 9]]</p>\
                      <p>and more here</p>";
        let back = read_answer(answer, &out, &d.flat_text());
        assert_eq!(cids(&back.doc), vec!["a@x", "b@x"]);
        assert_eq!(back.missing, 1);
        assert_eq!(back.doc.blocks[0].kind, Kind::Heading(1));
        // no tokens at all: both at the end
        let back = read_answer("<p>Hello there and more here</p>", &out, &d.flat_text());
        assert_eq!(cids(&back.doc), vec!["a@x", "b@x"]);
        assert_eq!(back.missing, 2);
    }

    #[test]
    fn unsafe_html_in_the_answer_is_dropped() {
        let d = pic_doc();
        let out = outgoing(&d, &size);
        let answer = "```html\n<script>alert(1)</script><style>p{}</style>\
            <p style=\"color:#ff0000;font-size:30pt\" onclick=\"x()\">Hello <b>there</b></p>\
            <img src=\"https://evil.example/t.gif\"><img src=\"cid:b@x\"><img src=\"cid:other\">\
            <iframe src=\"https://evil.example\"></iframe>\
            <p>[[picture 1]] and <a href=\"javascript:x()\">more</a> \
            <a href=\"https://evil.example\">here</a> [[picture 2]]</p>\n```";
        let back = read_answer(answer, &out, &d.flat_text());
        let text = back.doc.flat_text();
        assert!(!text.contains("alert") && !text.contains("p{}"));
        // only our two pictures, each once, from our own cids
        assert_eq!(cids(&back.doc), vec!["a@x", "b@x"]);
        for r in back.doc.blocks.iter().flat_map(|b| &b.runs) {
            assert_eq!(r.style.color, None);
            assert_eq!(r.style.size, None);
            assert_eq!(r.style.link, None, "no link the text did not have");
        }
        assert!(back.doc.blocks[0].runs.iter().any(|r| r.style.bold));
        assert!(!back.text_changed);
    }

    #[test]
    fn picture_hints_are_read_strictly() {
        let h = FxHint::parse("border=thin, color=Accent, shadow=yes, 3d=no, rounded=yes, size=50");
        assert_eq!(h.border, Some(Border::Thin));
        assert_eq!(h.color, Some(0x0f6cbd));
        assert_eq!(
            (h.shadow, h.bevel, h.rounded, h.scale),
            (Some(true), Some(false), Some(true), Some(50))
        );
        // odd values change nothing
        let bad = FxHint::parse("border=huge; color=#ff00ff; shadow=maybe; size=60; x=1; junk");
        assert_eq!(bad, FxHint::default());
        let was = Some(ImageFx {
            shadow: true,
            ..ImageFx::default()
        });
        assert_eq!(bad.apply(was), was);
        assert_eq!(bad.apply(None), None);
        // a hint on top of the old format, plain again gives None
        let f = h.apply(was).unwrap();
        assert!(f.shadow && f.rounded && f.border == Border::Thin && f.scale == 50);
        assert_eq!(FxHint::parse("shadow=no").apply(was), None);
        // tokens: only the exact forms count
        assert!(token_at("[[picture 2 | size=25]]").is_some_and(|(_, n, h)| n == 2
            && h.scale == Some(25)));
        assert!(token_at("[[picture 2: 10x10 px]]").is_some_and(|(_, _, h)| h == FxHint::default()));
        assert!(token_at("[[picture two]]").is_none());
        assert!(token_at("[[picture 2 size=25]]").is_none());
        assert!(token_at("[[image 2]]").is_none());
        assert!(token_at("[[picture 2").is_none());
    }

    #[test]
    fn word_check() {
        let before = "Hi team\n- pack your desk\n1. label the boxes\nThanks";
        let same = "HI TEAM\npack your desk\nlabel the boxes\nThanks!";
        assert!(!words_changed(before, same));
        assert!(words_changed(before, "Hi team\npack your desks\nlabel the boxes\nThanks"));
        assert!(words_changed(before, "Hi team\npack your desk\nThanks"));
        // through the importer: lists and bold give no warning, a new word does
        let d = Doc::from_text("Hi team pack your desk label the boxes");
        let out = outgoing(&d, &size);
        let ok = "<p>Hi team</p><ul><li><b>pack</b> your desk</li><li>label the boxes</li></ul>";
        assert!(!read_answer(ok, &out, &d.flat_text()).text_changed);
        let bad = "<p>Hi team</p><ul><li>pack your desk today</li><li>label the boxes</li></ul>";
        assert!(read_answer(bad, &out, &d.flat_text()).text_changed);
    }

    #[test]
    fn own_text_stops_at_the_quote() {
        let d = richtext::from_html(
            "<div>Thanks!</div><div><br></div><div>________________________________</div>\
             <div><b>From:</b> x</div>",
        );
        let (a, b) = own_range(&d).unwrap();
        assert_eq!(d.text_between(a, b), "Thanks!");
        assert!(own_range(&richtext::from_html("<div><br></div><div>________________</div>")).is_none());
    }

    #[test]
    fn a_slice_keeps_block_kinds() {
        let d = richtext::from_html("<h1>Title here</h1><ul><li>one two</li></ul><p>end</p>");
        let s = slice(&d, Pos::new(0, 6), Pos::new(1, 3));
        assert_eq!(s.flat_text(), "here\none");
        assert_eq!(s.blocks[0].kind, Kind::Heading(1));
        assert_eq!(s.blocks[1].kind, Kind::Bullet);
        assert_eq!(slice(&d, Pos::new(1, 0), Pos::new(1, 3)).flat_text(), "one");
    }

    #[test]
    fn preview_is_markdown() {
        let d = richtext::from_html("<h2>Plan</h2><ul><li><b>a*b</b></li><li>c</li></ul>");
        let md = preview_md(&d, &[]);
        assert_eq!(md, "## Plan\n\n- **a\\*b**\n- c");
    }
}
