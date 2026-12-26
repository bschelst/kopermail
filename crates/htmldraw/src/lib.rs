// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The new way to draw an html mail: laid out and painted in this process, no browser.
//! It gives the same as the browser renderer (a picture plus the boxes of the links and
//! the lines of text), so the reader does not see a difference in how to use it.
//!
//! Only pictures inside the mail (data: urls) are loaded. Nothing goes over the network:
//! a mail with "Show pictures" still goes to the browser renderer, with its own rules.

use std::sync::Arc;

use anyhow::{Result, bail};
use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use base64::Engine as _;
use blitz_dom::{BaseDocument, DocumentConfig, Node, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::net::{NetHandler, NetProvider, Request};
use blitz_traits::shell::{ColorScheme, Viewport};
use session::{LinkBox, MAX_HEIGHT, RenderedMail, TextBox};

mod native;
pub use native::{Item, Page, Picture, Rgba, TextRun, layout};

/// a bigger mail goes to the browser renderer, like it is cut there too
const MAX_HTML: usize = 4 * 1024 * 1024;
/// tags inside each other: the layout calls itself for each level, too deep is a full stack
/// and that ends the whole app
const MAX_NESTED: usize = 200;
/// the mail with its pictures in it. The same picture a thousand times was gigabytes
const MAX_FILLED: usize = 64 * 1024 * 1024;
/// one picture inside the mail
const MAX_DATA_URL: usize = 8 * 1024 * 1024;
/// device pixels of one picture, the same bound as the browser renderer (~160 MB rgba)
const MAX_PIXELS: f32 = 40_000_000.;
/// the most lines and links kept, a huge newsletter stays bounded
const MAX_BOXES: usize = 20_000;
/// the widest page, the same as the widest layout `open` takes
const MAX_WIDTH: u32 = 4000;

/// Our own rules on top of the default: styled links are buttons in most mails (padding
/// and a background), they need a box of their own for that.
const EXTRA_CSS: &str = "a[style*=\"padding\"]{display:inline-block}";

/// Draw `html` at `width` css pixels, `scale` device pixels per css pixel.
pub fn draw(html: &str, width: u32, scale: f32) -> Result<RenderedMail> {
    let mut doc = open(html, width, scale)?;
    // laid out at `width`, drawn as wide as what is in it (a wide table), the window
    // scrolls sideways
    let layout_width = width;
    let width = content_width(&doc, width);
    let content = doc.root_element().final_layout().size.height.ceil().max(1.) as u32;
    let max_h = MAX_HEIGHT.min((MAX_PIXELS / (width as f32 * scale * scale)) as u32);
    let height = content.clamp(1, max_h);
    let cut = content > height;
    doc.set_viewport(viewport(layout_width, height, scale));
    doc.resolve(0.0);

    let (pw, ph) = (device(width, scale), device(height, scale));
    let rgba = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, f64::from(scale), pw, ph, 0, 0),
        pw,
        ph,
    );
    let png = to_png(&rgba, pw, ph)?;
    let (links, text) = boxes(&doc, height as f32);
    Ok(RenderedMail {
        png,
        width,
        height,
        links,
        text,
        pictures: Vec::new(),
        cut,
    })
}

/// The mail parsed, styled and laid out once at a height of 800.
fn open(html: &str, width: u32, scale: f32) -> Result<HtmlDocument> {
    if html.len() > MAX_HTML {
        bail!("mail too big for the new drawing");
    }
    if !(0.5..=4.0).contains(&scale) || !(200..=4000).contains(&width) {
        bail!("width or scale out of range");
    }
    if nested_deep(html) {
        bail!("mail too deep for the new drawing");
    }
    let html = with_font_fallbacks(html);
    let config = DocumentConfig {
        viewport: Some(viewport(width, 800, scale)),
        ua_stylesheets: vec![
            UserAgentStylesheet::default_sheet(),
            UserAgentStylesheet::parse(EXTRA_CSS),
        ],
        net_provider: Some(Arc::new(InlineOnly)),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(&html, config);
    // the pictures inside the mail came in while parsing, now they are applied
    doc.handle_messages();
    doc.resolve(0.0);
    Ok(doc)
}

/// More then MAX_NESTED tags open at the same time. Counted on the text, a tag that closes
/// itself (or is forgotten often, like p and li) does not count.
fn nested_deep(html: &str) -> bool {
    const FLAT: [&str; 24] = [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track",
        "wbr", "p", "li", "td", "th", "tr", "option", "dt", "dd", "tbody", "thead",
    ];
    let mut depth = 0usize;
    for part in html.split('<').skip(1) {
        let (closes, rest) = match part.strip_prefix('/') {
            Some(r) => (true, r),
            None => (false, part),
        };
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
        let name = &rest[..end];
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) || FLAT.iter().any(|f| f.eq_ignore_ascii_case(name)) {
            continue;
        }
        if closes {
            depth = depth.saturating_sub(1);
        } else {
            depth += 1;
            if depth > MAX_NESTED {
                return true;
            }
        }
    }
    false
}

/// The right edge of the widest box, at least `width`, at most the widest the drawing
/// takes. The layout itself stays at `width`, only the page is wider.
pub(crate) fn content_width(doc: &BaseDocument, width: u32) -> u32 {
    let mut right = width as f32;
    doc.visit(|_, node| {
        // text and comment nodes have no layout, asking it panics in blitz
        if node.element_data().is_none() {
            return;
        }
        let l = node.final_layout();
        let x = node.absolute_position(0., 0.).x + l.size.width;
        if x.is_finite() && x > right {
            right = x;
        }
    });
    (right.ceil() as u32).min(MAX_WIDTH)
}

fn viewport(width: u32, height: u32, scale: f32) -> Viewport {
    Viewport::new(
        device(width, scale),
        device(height, scale),
        scale,
        ColorScheme::Light,
    )
}

fn device(css: u32, scale: f32) -> u32 {
    (css as f32 * scale).round().max(1.) as u32
}

/// Fonts of windows that are not on every pc, with the free font that has the same
/// sizes as the last choice (so a line breaks where it would in outlook).
fn with_font_fallbacks(html: &str) -> String {
    const SWAPS: [(&str, &str); 3] = [
        ("Calibri", "Calibri,Carlito"),
        ("Cambria", "Cambria,Caladea"),
        ("Segoe UI", "Segoe UI,Arial"),
    ];
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    // only inside a font-family value: up to its ; or the end of the style
    while let Some(i) = find_ci(rest, "font-family") {
        let (before, from) = rest.split_at(i);
        out.push_str(before);
        let end = from.find([';', '}', '>', '\n']).unwrap_or(from.len());
        let mut value = from[..end].to_owned();
        for (name, with) in SWAPS {
            if find_ci(&value, name).is_some() && find_ci(&value, &with[name.len() + 1..]).is_none()
            {
                value = replace_ci_once(&value, name, with);
            }
        }
        out.push_str(&value);
        rest = &from[end..];
    }
    out.push_str(rest);
    out
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    (0..=h.len().checked_sub(n.len())?).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

fn replace_ci_once(s: &str, name: &str, with: &str) -> String {
    match find_ci(s, name) {
        Some(i) => format!("{}{}{}", &s[..i], with, &s[i + name.len()..]),
        None => s.to_owned(),
    }
}

/// The picture on white (the reader shows mail on white), as png.
fn to_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>> {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for px in rgba.as_chunks::<4>().0 {
        let a = u32::from(px[3]);
        for c in &px[..3] {
            rgb.push(((u32::from(*c) * a + 255 * (255 - a)) / 255) as u8);
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(out)
}

/// The link of a node: the href of the nearest <a> above it, only web and mail links
/// (the same as the browser renderer lets through).
fn link_of<'a>(doc: &'a BaseDocument, mut node: &'a Node) -> Option<String> {
    for _ in 0..64 {
        if let Some(el) = node.element_data()
            && &*el.name.local == "a"
            && let Some(href) = el.attr(blitz_dom::local_name!("href"))
        {
            let h = href.trim();
            let ok = ["https://", "http://", "mailto:"]
                .iter()
                .any(|p| h.len() > p.len() && h.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)));
            return ok.then(|| h.to_owned());
        }
        node = doc.get_node(node.parent?)?;
    }
    None
}

/// The lines of text and the links, in css pixels on the picture.
fn boxes(doc: &BaseDocument, max_y: f32) -> (Vec<LinkBox>, Vec<TextBox>) {
    let mut links: Vec<LinkBox> = Vec::new();
    let mut text: Vec<TextBox> = Vec::new();
    doc.visit(|_, node| {
        if links.len() + text.len() >= MAX_BOXES {
            return;
        }
        let Some(tl) = node
            .element_data()
            .and_then(|e| e.inline_layout_data.as_deref())
        else {
            return;
        };
        let l = node.final_layout();
        let at = node.absolute_position(0., 0.);
        let (ox, oy) = (
            at.x + l.padding.left + l.border.left,
            at.y + l.padding.top + l.border.top + tl.block_offset,
        );
        for line in tl.layout.lines() {
            let m = line.metrics();
            let (y, h) = (
                oy + m.block_min_coord,
                m.block_max_coord - m.block_min_coord,
            );
            if y >= max_y {
                break;
            }
            let words: String = tl
                .text
                .get(line.text_range())
                .unwrap_or_default()
                .chars()
                .filter(|c| *c != '\u{FFFC}')
                .collect();
            let words = words.trim_end();
            if !words.trim().is_empty() {
                // same width for every letter: a code font. A few letters say nothing
                let wide: Vec<f32> = line
                    .runs()
                    .flat_map(|r| r.clusters().map(|c| c.advance()).collect::<Vec<_>>())
                    .filter(|a| *a > 0.)
                    .collect();
                let mono = wide.len() > 5 && wide.iter().all(|a| (a - wide[0]).abs() < 0.1);
                text.push(TextBox {
                    mono,
                    // the text itself (offset + advance), not the room of the line:
                    // a box wider than its text made a copy cut off the end
                    x: ox + m.offset,
                    y,
                    w: m.advance,
                    h,
                    text: words.to_owned(),
                    ..Default::default()
                });
            }
            for item in line.items() {
                let parley::layout::PositionedLayoutItem::GlyphRun(run) = item else {
                    continue;
                };
                let Some(span) = doc.get_node(run.style().brush.id) else {
                    continue;
                };
                if let Some(url) = link_of(doc, span) {
                    links.push(LinkBox {
                        x: ox + run.offset(),
                        y,
                        w: run.advance(),
                        h,
                        url,
                    });
                }
            }
        }
    });
    // links with a box of their own (a button made of an <a>)
    doc.visit(|id, node| {
        if links.len() >= MAX_BOXES {
            return;
        }
        let is_a = node.element_data().is_some_and(|e| &*e.name.local == "a");
        if !is_a {
            return;
        }
        let (Some(url), Some(r)) = (link_of(doc, node), doc.get_client_bounding_rect(id)) else {
            return;
        };
        if r.width > 1. && r.height > 1. && (r.y as f32) < max_y {
            links.push(LinkBox {
                x: r.x as f32,
                y: r.y as f32,
                w: r.width as f32,
                h: r.height as f32,
                url,
            });
        }
    });
    (links, text)
}

/// pictures fetched for one mail at most
pub const MAX_PICTURES: usize = 40;

/// The web addresses of the pictures of a mail (`<img src="https://...">`), each once,
/// in the order they come. Only http and https.
pub fn picture_urls(html: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(i) = find_ci(rest, "<img") {
        rest = &rest[i + 4..];
        let tag_end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..tag_end];
        if let Some(url) = attr_value(tag, "src") {
            let u = url.trim();
            let web = ["https://", "http://"]
                .iter()
                .any(|p| u.len() > p.len() && u.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)));
            if web && !out.iter().any(|x| x == u) {
                out.push(u.to_owned());
                if out.len() >= MAX_PICTURES {
                    break;
                }
            }
        }
        rest = &rest[tag_end..];
    }
    out
}

/// The value of `name="..."` (or '...') in the inside of a tag.
fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = find_ci(&tag[from..], name) {
        let at = from + i;
        // a whole attribute name: not the end of "data-src"
        let before = tag[..at].chars().last();
        let after = tag[at + name.len()..].trim_start();
        if before.is_none_or(|c| c.is_whitespace())
            && let Some(v) = after.strip_prefix('=')
        {
            let v = v.trim_start();
            let quote = v.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &v[1..];
                return body.find(quote).map(|e| &body[..e]);
            }
            let end = v.find(|c: char| c.is_whitespace()).unwrap_or(v.len());
            return Some(&v[..end]);
        }
        from = at + name.len();
    }
    None
}

/// The mail with fetched pictures put in as data: urls (`pictures`: url, media type,
/// bytes). Only a src that is exactly one of the urls is replaced.
pub fn with_pictures(html: &str, pictures: &[(String, String, Vec<u8>)]) -> String {
    let mut out = html.to_owned();
    for (url, mime, bytes) in pictures {
        let mime = if mime.starts_with("image/") && !mime.contains(['"', '\'', '<', '>']) {
            mime.as_str()
        } else {
            continue;
        };
        let data = format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        // the url as it stands in the html: with & written as &amp; too
        for form in [url.clone(), url.replace('&', "&amp;")] {
            for q in ['"', '\''] {
                let from = format!("{q}{form}{q}");
                let grows = out.matches(&from).count().saturating_mul(data.len());
                if grows == 0 || out.len().saturating_add(grows) > MAX_FILLED {
                    continue;
                }
                out = out.replace(&from, &format!("{q}{data}{q}"));
            }
        }
    }
    out
}

/// Only pictures inside the mail itself; anything on the network is refused.
struct InlineOnly;

impl NetProvider for InlineOnly {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        match data_url(&url) {
            Some(bytes) => handler.bytes(url, bytes.into()),
            None => handler.error(url, "not loaded".into()),
        }
    }
}

/// The bytes of a data: url, base64 or plain, None for anything else or too big.
fn data_url(url: &str) -> Option<Vec<u8>> {
    url.get(..5).filter(|p| p.eq_ignore_ascii_case("data:"))?;
    let (meta, payload) = url[5..].split_once(',')?;
    if payload.len() > MAX_DATA_URL * 2 {
        return None;
    }
    let bytes = if meta.to_ascii_lowercase().ends_with(";base64") {
        let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean)
            .ok()?
    } else {
        percent_decode(payload)
    };
    (bytes.len() <= MAX_DATA_URL).then_some(bytes)
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = b
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_get_a_fallback_only_in_font_family() {
        let html = "<p style=\"font-family:Calibri,sans-serif\">Calibri is a font</p>";
        let out = with_font_fallbacks(html);
        assert!(
            out.contains("font-family:Calibri,Carlito,sans-serif"),
            "{out}"
        );
        assert!(out.contains(">Calibri is a font<"), "text stays: {out}");
        // already there: not twice
        let again = with_font_fallbacks(&out);
        assert_eq!(again.matches("Carlito").count(), 1);
    }

    #[test]
    fn a_picture_a_thousand_times_does_not_fill_the_memory() {
        let html = "<img src=\"https://x.example/a\">".repeat(1000);
        let pics = vec![("https://x.example/a".to_owned(), "image/png".to_owned(), vec![1; 1024 * 1024])];
        assert_eq!(with_pictures(&html, &pics), html);
        let one = "<img src=\"https://x.example/a\">";
        assert!(with_pictures(one, &pics).len() > 1024 * 1024);
    }

    #[test]
    fn deep_html_goes_to_the_browser() {
        let deep = |n: usize| format!("{}x{}", "<div>".repeat(n), "</div>".repeat(n));
        assert!(draw(&deep(5000), 600, 1.).is_err());
        // the deepest that is drawn, on a stack as small as the one of the app
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || assert!(draw(&deep(MAX_NESTED - 5), 600, 1.).is_ok()))
            .unwrap()
            .join()
            .unwrap();
        // many next to each other is not deep, nor a p or li that nobody closed
        assert!(!nested_deep(&"<div><b>x</b></div>".repeat(5000)));
        assert!(!nested_deep(&"<p>x<br><li>y".repeat(5000)));
    }

    #[test]
    fn picture_urls_and_back() {
        // byte 7 and 8 in the middle of a letter
        assert!(picture_urls("<img src=\"1234567é.png\"><img src=\"日本語日本語\">").is_empty());
        let html = "<p><img width=1 src=\"https://a.example/x.png?a=1&amp;b=2\">\
                    <IMG SRC='http://b.example/y.gif'><img data-src=\"https://no.example\">\
                    <img src=\"cid:abc\"><img src=\"https://a.example/x.png?a=1&amp;b=2\"></p>";
        let urls = picture_urls(html);
        assert_eq!(
            urls,
            vec![
                "https://a.example/x.png?a=1&amp;b=2",
                "http://b.example/y.gif"
            ]
        );
        let pics = vec![(
            "http://b.example/y.gif".to_owned(),
            "image/gif".to_owned(),
            b"GIF".to_vec(),
        )];
        let out = with_pictures(html, &pics);
        assert!(out.contains("'data:image/gif;base64,R0lG'"), "{out}");
        // a type that is no picture is never put in
        let bad = vec![(
            "http://b.example/y.gif".to_owned(),
            "text/html".into(),
            vec![1],
        )];
        assert_eq!(with_pictures(html, &bad), html);
    }

    #[test]
    fn data_urls_only() {
        assert_eq!(
            data_url("data:text/plain;base64,aGk="),
            Some(b"hi".to_vec())
        );
        assert_eq!(data_url("data:text/plain,a%20b"), Some(b"a b".to_vec()));
        assert_eq!(data_url("https://example.com/x.png"), None);
        assert_eq!(data_url("data:nocomma"), None);
    }

    #[test]
    fn a_mail_is_drawn_with_its_text_and_links() {
        let html = "<html><body><p>Hello <a href=\"https://example.com\">there</a></p>\
                    <p><a href=\"javascript:alert(1)\">bad</a></p>\
                    <p><a href=\"日本語日本語\">other</a></p></body></html>";
        let m = draw(html, 600, 1.0).expect("drawn");
        assert_eq!(m.width, 600);
        assert!(m.png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(
            m.text.iter().any(|t| t.text.contains("Hello there")),
            "{:?}",
            m.text
        );
        assert!(
            m.links.iter().all(|l| l.url.starts_with("https://")),
            "{:?}",
            m.links
        );
        assert!(!m.links.is_empty(), "the link has a box");
        // a short line in a wide page: its box is as wide as the text, not the page
        let line = m
            .text
            .iter()
            .find(|t| t.text.contains("Hello"))
            .map(|t| t.w);
        assert!(line.is_some_and(|w| w > 10. && w < 300.), "{line:?}");
    }
}
