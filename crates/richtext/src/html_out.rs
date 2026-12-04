// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Document to mail html, in the shape outlook web writes it: a div per paragraph,
//! h1-h3, ul/ol for lists, spans with inline styles. Every value that goes in is checked
//! here, so the html is safe without a sanitizer after it.

use crate::ImageFx;
use crate::model::{Align, Block, Doc, Kind, Run, Style};

/// Size in css px for a picture (cid, format), None leaves it to the reader.
pub type ImageSize<'a> = &'a dyn Fn(&str, Option<&ImageFx>) -> Option<(u32, u32)>;

struct Opts<'a> {
    size: ImageSize<'a>,
    /// false for a sent mail: its pixels have the effect already
    keep_fx: bool,
}

const INDENT_PX: u32 = 40;

/// `prev_space` runs over the whole block, so only the 2nd space of a row gets nbsp.
fn escape(text: &str, out: &mut String, prev_space: &mut bool) {
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            // runs of spaces stay visible like in the editor
            ' ' if *prev_space => out.push_str("&nbsp;"),
            _ => out.push(c),
        }
        *prev_space = c == ' ';
    }
}

fn color(c: u32) -> String {
    format!("#{:06x}", c & 0xff_ffff)
}

/// letters, digits, space, comma, dash and quotes: enough for a font list
fn safe_font(f: &str) -> Option<String> {
    let ok = !f.is_empty()
        && f.len() <= 120
        && f.chars().all(|c| c.is_alphanumeric() || " ,-'".contains(c));
    ok.then(|| f.to_owned())
}

pub(crate) fn safe_url(u: &str) -> Option<String> {
    let l = u.trim().to_ascii_lowercase();
    let ok = (l.starts_with("https://") || l.starts_with("http://") || l.starts_with("mailto:"))
        && u.len() <= 2048
        && !u
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '"' || c == '<' || c == '>');
    ok.then(|| u.trim().to_owned())
}

fn safe_cid(c: &str) -> Option<&str> {
    let ok = !c.is_empty()
        && c.len() <= 200
        && c.chars()
            .all(|c| c.is_ascii_alphanumeric() || "@.-_".contains(c));
    ok.then_some(c)
}

fn span_style(s: &Style) -> String {
    let mut css = Vec::new();
    if let Some(c) = s.color {
        css.push(format!("color:{}", color(c)));
    }
    if let Some(c) = s.highlight {
        css.push(format!("background-color:{}", color(c)));
    }
    if let Some(f) = s.font.as_deref().and_then(safe_font) {
        css.push(format!("font-family:{f}"));
    }
    if let Some(sz) = s.size {
        css.push(format!("font-size:{}pt", sz.clamp(6, 96)));
    }
    css.join(";")
}

fn img_html(cid: &str, fx: Option<&ImageFx>, o: &Opts, out: &mut String) {
    out.push_str(&format!("<img src=\"cid:{cid}\""));
    // width and height for outlook and gmail, they skip the css; height:auto keeps the
    // shape when max-width makes it smaller
    match (o.size)(cid, fx) {
        Some((w, h)) => out.push_str(&format!(
            " width=\"{}\" height=\"{}\" style=\"max-width:100%;height:auto\"",
            w.clamp(1, 10_000),
            h.clamp(1, 10_000)
        )),
        None => out.push_str(" style=\"max-width:100%\""),
    }
    if o.keep_fx
        && let Some(fx) = fx.filter(|f| !f.is_plain())
    {
        // only switches and a hex colour, see ImageFx::to_attr
        out.push_str(&format!(" data-kfx=\"{}\"", fx.to_attr()));
    }
    out.push('>');
}

fn run_html(r: &Run, o: &Opts, out: &mut String, prev_space: &mut bool) {
    let s = &r.style;
    if let Some(cid) = s.image.as_deref().and_then(safe_cid) {
        img_html(cid, s.image_fx.as_ref(), o, out);
        *prev_space = false;
        return;
    }
    let link = s.link.as_deref().and_then(safe_url);
    if let Some(u) = &link {
        out.push_str(&format!("<a href=\"{}\">", u.replace('&', "&amp;")));
    }
    let css = span_style(s);
    if !css.is_empty() {
        out.push_str(&format!("<span style=\"{css}\">"));
    }
    let tags: Vec<&str> = [
        (s.bold, "b"),
        (s.italic, "i"),
        (s.underline, "u"),
        (s.strike, "s"),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, t)| *t)
    .collect();
    for t in &tags {
        out.push_str(&format!("<{t}>"));
    }
    escape(&r.text, out, prev_space);
    for t in tags.iter().rev() {
        out.push_str(&format!("</{t}>"));
    }
    if !css.is_empty() {
        out.push_str("</span>");
    }
    if link.is_some() {
        out.push_str("</a>");
    }
}

fn block_css(b: &Block, extra_indent: bool) -> String {
    let mut css = Vec::new();
    match b.align {
        Align::Left => {}
        Align::Center => css.push("text-align:center".to_owned()),
        Align::Right => css.push("text-align:right".to_owned()),
        Align::Justify => css.push("text-align:justify".to_owned()),
    }
    if extra_indent && b.indent > 0 {
        css.push(format!("margin-left:{}px", u32::from(b.indent) * INDENT_PX));
    }
    css.join(";")
}

fn content(b: &Block, o: &Opts, out: &mut String) {
    if b.is_empty() {
        out.push_str("<br>");
    }
    // a space at the very start of a block would vanish in html
    let mut prev_space = true;
    for r in &b.runs {
        run_html(r, o, out, &mut prev_space);
    }
}

fn open(tag: &str, css: &str, out: &mut String) {
    if css.is_empty() {
        out.push_str(&format!("<{tag}>"));
    } else {
        out.push_str(&format!("<{tag} style=\"{css}\">"));
    }
}

pub fn to_html(doc: &Doc) -> String {
    to_html_with(doc, &|_, _| None, true)
}

/// Html with sizes on the pictures. `keep_fx` false leaves the format out, for a mail
/// whose pictures have the effect in their pixels already.
pub fn to_html_with(doc: &Doc, size: ImageSize, keep_fx: bool) -> String {
    let o = Opts { size, keep_fx };
    let mut out = String::new();
    let n = doc.blocks.len();
    let mut i = 0;
    while i < n {
        match doc.table_span(i) {
            Some((_, e)) => {
                table_html(doc, i, e.max(i + 1), &o, &mut out);
                i = e.max(i + 1);
            }
            None => {
                let e = (i..n).find(|&j| doc.blocks[j].cell.is_some()).unwrap_or(n);
                flow_html(doc, i, e, &o, &mut out);
                i = e;
            }
        }
    }
    out
}

/// Cell style for outlook and gmail: they keep inline css on td, not on the table.
const TD: &str = "<td style=\"border:1px solid #c8c8c8;padding:4px 8px;vertical-align:top\">";

/// One table: a row per row number, a td per cell, the blocks of a cell inside it.
fn table_html(doc: &Doc, s: usize, e: usize, o: &Opts, out: &mut String) {
    out.push_str("<table style=\"border-collapse:collapse;width:100%\">");
    let mut row = None;
    let mut i = s;
    while i < e {
        let cell = doc.blocks[i].cell;
        let r = cell.map(|c| c.row);
        if row != Some(r) {
            if row.is_some() {
                out.push_str("</tr>");
            }
            out.push_str("<tr>");
            row = Some(r);
        }
        let mut j = i + 1;
        while j < e && doc.blocks[j].cell == cell {
            j += 1;
        }
        out.push_str(TD);
        flow_html(doc, i, j, o, out);
        out.push_str("</td>");
        i = j;
    }
    if row.is_some() {
        out.push_str("</tr>");
    }
    out.push_str("</table>");
}

/// Blocks `from..to` as divs, headings, lists and quotes.
fn flow_html(doc: &Doc, from: usize, to: usize, o: &Opts, out: &mut String) {
    let blocks = &doc.blocks[..to.min(doc.blocks.len())];
    let mut i = from;
    while i < blocks.len() {
        let b = &blocks[i];
        match b.kind {
            Kind::Bullet | Kind::Numbered => {
                // one list per run of items of the same kind and indent
                let tag = if b.kind == Kind::Bullet { "ul" } else { "ol" };
                let list_css = if b.indent > 0 {
                    format!(
                        "margin-top:0;margin-bottom:0;margin-left:{}px",
                        u32::from(b.indent) * INDENT_PX
                    )
                } else {
                    "margin-top:0;margin-bottom:0".to_owned()
                };
                // the editor counts on over deeper items, the mail must show the same
                let start = if b.kind == Kind::Numbered {
                    doc.number_of(i)
                } else {
                    1
                };
                if start > 1 {
                    out.push_str(&format!("<{tag} start=\"{start}\" style=\"{list_css}\">"));
                } else {
                    open(tag, &list_css, out);
                }
                while i < blocks.len() && blocks[i].kind == b.kind && blocks[i].indent == b.indent {
                    open("li", &block_css(&blocks[i], false), out);
                    content(&blocks[i], o, out);
                    out.push_str("</li>");
                    i += 1;
                }
                out.push_str(&format!("</{tag}>"));
                continue;
            }
            Kind::Heading(n) => {
                let n = n.clamp(1, 3);
                let mut css = block_css(b, true);
                let base = "margin:12pt 0 3pt 0;color:#0f4761";
                css = if css.is_empty() {
                    base.to_owned()
                } else {
                    format!("{base};{css}")
                };
                open(&format!("h{n}"), &css, out);
                content(b, o, out);
                out.push_str(&format!("</h{n}>"));
            }
            Kind::Quote => {
                let base = "margin:0 0 0 0.8ex;border-left:2px solid #c8c8c8;padding-left:1ex";
                let css = block_css(b, true);
                let css = if css.is_empty() {
                    base.to_owned()
                } else {
                    format!("{base};{css}")
                };
                open("blockquote", &css, out);
                content(b, o, out);
                out.push_str("</blockquote>");
            }
            Kind::Paragraph => {
                open("div", &block_css(b, true), out);
                content(b, o, out);
                out.push_str("</div>");
            }
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Pos, Style};

    #[test]
    fn paragraphs_headings_lists_and_styles() {
        let mut d = Doc::from_text("Title\nhello world\none\ntwo\n");
        d.blocks[0].kind = Kind::Heading(1);
        d.blocks[2].kind = Kind::Bullet;
        d.blocks[3].kind = Kind::Bullet;
        d.blocks[1].align = Align::Center;
        d.format(Pos::new(1, 0), Pos::new(1, 5), |s| {
            s.bold = true;
            s.color = Some(0xc50f1f);
        });
        let h = to_html(&d);
        assert!(
            h.starts_with("<h1 style=\"margin:12pt 0 3pt 0;color:#0f4761\">Title</h1>"),
            "{h}"
        );
        assert!(h.contains("<div style=\"text-align:center\"><span style=\"color:#c50f1f\"><b>hello</b></span> world</div>"), "{h}");
        assert!(
            h.contains("<ul style=\"margin-top:0;margin-bottom:0\"><li>one</li><li>two</li></ul>"),
            "{h}"
        );
        assert!(h.ends_with("<div><br></div>"));
    }

    #[test]
    fn numbering_goes_on_after_a_deeper_item() {
        let mut d = Doc::from_text("a\nb\nc");
        d.blocks_mut(Pos::new(0, 0), Pos::new(2, 0), |b| b.kind = Kind::Numbered);
        d.blocks[1].indent = 1;
        let h = to_html(&d);
        assert!(h.contains("<ol start=\"2\""), "{h}");
        let mut l = Doc::from_text("x");
        l.format(Pos::new(0, 0), Pos::new(0, 1), |s| {
            s.link = Some("https://a.b/?x=1&copy=2".into())
        });
        assert!(to_html(&l).contains("href=\"https://a.b/?x=1&amp;copy=2\""));
    }

    #[test]
    fn values_are_checked() {
        let mut d = Doc::from_text("x <y> & z");
        d.format(Pos::new(0, 0), Pos::new(0, 1), |s| {
            s.link = Some("javascript:alert(1)".into());
            s.font = Some("Arial\"><script>".into());
        });
        let h = to_html(&d);
        assert!(!h.contains("javascript") && !h.contains("<script"), "{h}");
        assert!(h.contains("&lt;y&gt; &amp; z"));
        let mut i = Doc::new();
        i.insert_image(Pos::default(), "a\" onerror=\"x");
        assert!(!to_html(&i).contains("onerror"));
        let _ = Style::default();
    }

    #[test]
    fn picture_format_goes_out_and_back_in() {
        let fx = crate::ImageFx {
            border: crate::Border::Thin,
            border_color: 0x000000,
            shadow: true,
            rounded: true,
            scale: 50,
            ..crate::ImageFx::default()
        };
        let mut d = Doc::from_text("see ");
        d.insert_image(Pos::new(0, 4), "pic1@x");
        d.set_picture_fx(Pos::new(0, 4), Some(fx));
        let h = to_html(&d);
        assert!(h.contains("data-kfx=\"b1;c000000;s;r;z50\""), "{h}");
        let back = crate::from_html(&h);
        let pic = back.blocks[0]
            .runs
            .iter()
            .find(|r| r.style.image.is_some())
            .unwrap();
        assert_eq!(pic.style.image.as_deref(), Some("pic1@x"));
        assert_eq!(pic.style.image_fx, Some(fx));
        // a draft opens again as it was
        assert_eq!(to_html(&back), h);
    }

    #[test]
    fn picture_sizes_and_baked_mail() {
        let mut d = Doc::new();
        d.insert_image(Pos::default(), "p1");
        d.set_picture_fx(
            Pos::default(),
            Some(crate::ImageFx {
                shadow: true,
                ..crate::ImageFx::default()
            }),
        );
        let sized = |cid: &str, fx: Option<&crate::ImageFx>| {
            (cid == "p1" && fx.is_some()).then_some((320, 200))
        };
        let h = to_html_with(&d, &sized, false);
        assert!(
            h.contains("<img src=\"cid:p1\" width=\"320\" height=\"200\" style=\"max-width:100%;height:auto\">"),
            "{h}"
        );
        // the sent mail has the effect in the pixels, no data-kfx to do it twice
        assert!(!h.contains("data-kfx"));
        assert!(to_html(&d).contains("style=\"max-width:100%\" data-kfx=\"s\""));
    }
}
