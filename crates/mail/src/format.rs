//! Html in and out. Received html is turned into styled text lines, nothing of it runs
//! and no remote image is loaded. Written mail is markdown that becomes html on send.

use html2text::render::RichAnnotation;
use pulldown_cmark::{Event, Options, Parser, html};

/// html2text wraps at this many columns, gpui wraps again to the pane width
const WRAP: usize = 160;
const MAX_HTML: usize = 4 * 1024 * 1024;
const MAX_URL: usize = 2048;

/// One run of text with the same style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mono: bool,
    /// only http, https and mailto, anything else is dropped
    pub link: Option<String>,
    /// an image we did not load, the text is its alt text
    pub image: bool,
}

pub type RichLine = Vec<Span>;

/// Only links we are willing to hand to the system browser.
pub fn safe_link(url: &str) -> Option<String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let ok = (lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:"))
        && url.len() <= MAX_URL
        // quotes and angle brackets would break out of an html attribute
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'));
    ok.then(|| url.to_owned())
}

fn cut(html: &str) -> &str {
    if html.len() <= MAX_HTML {
        return html;
    }
    let mut end = MAX_HTML;
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    &html[..end]
}

fn span(text: &str, tags: &[RichAnnotation]) -> Span {
    let mut s = Span {
        text: text.to_owned(),
        ..Span::default()
    };
    for t in tags {
        match t {
            RichAnnotation::Strong => s.bold = true,
            RichAnnotation::Emphasis => s.italic = true,
            RichAnnotation::Strikeout => s.strike = true,
            RichAnnotation::Code | RichAnnotation::Preformat(_) => s.mono = true,
            RichAnnotation::Link(url) => s.link = safe_link(url),
            RichAnnotation::Image(_) => s.image = true,
            _ => {}
        }
    }
    s
}

/// Received html as styled lines. A broken document still gives its text.
pub fn html_to_rich(html: &str) -> Vec<RichLine> {
    let cfg = html2text::config::rich().link_footnotes(false);
    let lines = plain_scripts_tree(&cfg, html).and_then(|t| cfg.render_to_lines(t, WRAP));
    match lines {
        Ok(lines) => lines
            .into_iter()
            .map(|line| {
                line.tagged_strings()
                    .filter(|t| !t.s.is_empty())
                    .map(|t| span(&t.s, &t.tag))
                    .collect()
            })
            .collect(),
        Err(e) => {
            tracing::debug!("html render failed: {e}");
            html_to_text(html)
                .lines()
                .map(|l| {
                    vec![Span {
                        text: l.to_owned(),
                        ..Span::default()
                    }]
                })
                .collect()
        }
    }
}

/// Plain text for quoting, agents and the search, links as footnotes.
pub fn html_to_text(html: &str) -> String {
    let cfg = html2text::config::plain();
    plain_scripts_tree(&cfg, html)
        .and_then(|t| cfg.render_to_string(t, WRAP))
        .unwrap_or_default()
}

/// Parses the html with `<sup>` and `<sub>` swapped for their content. html2text writes
/// them as "^{,99}" or as small digits, a price in a newsletter came out as "17^".
fn plain_scripts_tree<D: html2text::render::TextDecorator>(
    cfg: &html2text::config::Config<D>,
    html: &str,
) -> Result<html2text::RenderTree, html2text::Error> {
    let dom = cfg.parse_html(cut(html).as_bytes())?;
    unwrap_scripts(&dom.document);
    cfg.dom_to_render_tree(&dom)
}

/// Lifts the children of every sup and sub in to its parent. A loop and no recursion,
/// a mail with very deep nesting can not blow the stack this way.
fn unwrap_scripts(root: &html2text::Handle) {
    let is_script = |h: &html2text::Handle| {
        matches!(&h.data, html2text::Element { name, .. }
            if matches!(&*name.local, "sup" | "sub"))
    };
    let mut todo = vec![root.clone()];
    while let Some(node) = todo.pop() {
        let mut queue: std::collections::VecDeque<html2text::Handle> =
            std::mem::take(&mut *node.children.borrow_mut()).into();
        let mut kept = Vec::with_capacity(queue.len());
        while let Some(kid) = queue.pop_front() {
            if is_script(&kid) {
                let inner = std::mem::take(&mut *kid.children.borrow_mut());
                for g in inner.into_iter().rev() {
                    queue.push_front(g);
                }
                continue;
            }
            kid.parent.set(Some(std::rc::Rc::downgrade(&node)));
            todo.push(kid.clone());
            kept.push(kid);
        }
        *node.children.borrow_mut() = kept;
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Plain text as html, line breaks kept.
pub fn text_to_html(text: &str) -> String {
    escape(text).replace("\r\n", "\n").replace('\n', "<br>\n")
}

/// What the user typed (markdown) as html. Raw html in the text is shown as text, not
/// passed on, so a pasted `<script>` ends up visible and harmless.
pub fn markdown_to_html(md: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    // html the user typed comes in pieces, glue them so a tag over two lines is seen whole
    let mut events: Vec<Event> = Vec::new();
    let mut raw = String::new();
    let flush = |raw: &mut String, events: &mut Vec<Event>| {
        if !raw.is_empty() {
            events.push(Event::Html(crate::sanitize::sanitize(raw).into()));
            raw.clear();
        }
    };
    let md = crate::sanitize::drop_blocks(md);
    for ev in Parser::new_ext(&md, opts) {
        match ev {
            Event::Html(h) | Event::InlineHtml(h) => raw.push_str(&h),
            // every line break the user typed is a real one, like in outlook
            Event::SoftBreak => {
                flush(&mut raw, &mut events);
                events.push(Event::HardBreak);
            }
            other => {
                flush(&mut raw, &mut events);
                events.push(other);
            }
        }
    }
    flush(&mut raw, &mut events);
    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    // a link to javascript: or data: gets no href at all, a picture only cid or web
    table_borders(&strip_bad_srcs(&strip_bad_hrefs(&out)))
}

const CELL: &str = "border:1px solid #c8c8c8;padding:4px 8px;";

/// Markdown tables come without lines, outlook users expect the grid.
fn table_borders(html: &str) -> String {
    html.replace("<table>", "<table style=\"border-collapse:collapse\">")
        .replace("<td style=\"", &format!("<td style=\"{CELL}"))
        .replace("<th style=\"", &format!("<th style=\"{CELL}"))
        .replace("<td>", &format!("<td style=\"{CELL}\">"))
        .replace("<th>", &format!("<th style=\"{CELL}\">"))
}

/// The default look of a written mail, like new outlook: Aptos 11pt, black.
pub fn mail_font(html: &str) -> String {
    format!(
        "<div style=\"font-family:Aptos,Calibri,'Segoe UI',Helvetica,Arial,sans-serif;font-size:11pt;color:#000000\">{html}</div>"
    )
}

fn strip_bad_srcs(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("src=\"") {
        let (before, after) = rest.split_at(pos + 5);
        out.push_str(before);
        let end = after.find('"').unwrap_or(after.len());
        let url = &after[..end];
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("cid:")
            || safe_link(url).is_some_and(|_| !lower.starts_with("mailto:"))
        {
            out.push_str(url);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn strip_bad_hrefs(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("href=\"") {
        let (before, after) = rest.split_at(pos + 6);
        out.push_str(before);
        let end = after.find('"').unwrap_or(after.len());
        let url = &after[..end];
        if safe_link(&url.replace("&amp;", "&")).is_some() {
            out.push_str(url);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// The outlook look for mail without its own style: font, size, white page. A picture
/// pasted in outlook has its size in its own style ("width:14.6in;height:5.4in"), that
/// won from the max-width: the width was cut to the page, the height not, so it was
/// squashed. Those keep their shape now.
const BASE_STYLE: &str = "<style>html,body{background:#fff;color:#000;margin:0}\
body{padding:16px;font-family:'Segoe UI','Aptos',Calibri,'Helvetica Neue',Arial,sans-serif;\
font-size:14.5px;line-height:1.4;overflow-wrap:break-word}img{max-width:100%;height:auto}\
img[style*=width][style*=height]{max-width:100%!important;height:auto!important}\
pre{white-space:pre-wrap}blockquote{border-left:3px solid #c8c8c8;margin:0;padding-left:12px}</style>";

fn replace_ci(haystack: &str, needle: &str, with: &str) -> String {
    let lower = haystack.to_ascii_lowercase();
    let needle = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut last = 0;
    for (i, _) in lower.match_indices(&needle) {
        out.push_str(&haystack[last..i]);
        out.push_str(with);
        last = i + needle.len();
    }
    out.push_str(&haystack[last..]);
    out
}

/// `cid:<id>` to the data url, only where the id ends there: `cid:a@x` must not hit
/// `cid:a@x2`.
fn replace_cid(html: &str, cid: &str, data: &str) -> String {
    let needle = format!("cid:{}", cid.to_ascii_lowercase());
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    for (i, _) in lower.match_indices(&needle) {
        let end = i + needle.len();
        let next = lower[end..].chars().next();
        if next.is_some_and(|c| c.is_ascii_alphanumeric() || "@._-".contains(c)) {
            continue;
        }
        out.push_str(&html[last..i]);
        out.push_str(data);
        last = end;
    }
    out.push_str(&html[last..]);
    out
}

/// Html ready for the renderer: inline pictures as data urls, no meta refresh, the base
/// style first. Plain text mail becomes html too so it looks the same.
pub fn for_render(html: Option<&str>, text: &str, inline: &[(String, String)]) -> String {
    let mut body = match html {
        Some(h) => cut(h).to_owned(),
        None => {
            // ascii tables and tab columns only line up in a fixed width font
            let font = if lines_up(text) {
                "font-family:Consolas,'DejaVu Sans Mono','Liberation Mono',monospace;"
            } else {
                ""
            };
            format!(
                "<div style=\"white-space:pre-wrap;overflow-wrap:anywhere;tab-size:8;{font}\">{}</div>",
                escape(text)
            )
        }
    };
    for (cid, data) in inline {
        body = replace_cid(&body, cid, data);
    }
    // a refresh could load another page into the renderer
    body = replace_ci(&body, "http-equiv", "data-blocked-equiv");
    format!("{BASE_STYLE}{body}")
}

/// The html cut before a row, block or line break after about `at` bytes, and whether
/// it was cut. No good place in the second half (one huge picture): all of it.
pub fn trim_html(html: &str, at: usize) -> (&str, bool) {
    if html.len() <= at {
        return (html, false);
    }
    let mut end = at;
    while end > 0 && !html.is_char_boundary(end) {
        end -= 1;
    }
    let head = html[..end].to_ascii_lowercase();
    let cut = ["<tr", "<div", "<p", "<li", "<br", "<table"]
        .iter()
        .filter_map(|t| head.rfind(t))
        .max()
        .filter(|&i| i > at / 2);
    match cut {
        Some(i) => (&html[..i], true),
        None => (html, false),
    }
}

/// End tags for the tables a cut html left open, so what comes after it does not land
/// inside the last table cell.
pub fn close_tables(part: &str) -> String {
    let lower = part.to_ascii_lowercase();
    let open = lower.matches("<table").count();
    let closed = lower.matches("</table").count();
    "</table>".repeat(open.saturating_sub(closed))
}

/// A plain text with columns in it: a few ascii table lines ("+---+", "| a | b |")
/// or lines with tabs between words.
fn lines_up(text: &str) -> bool {
    let hits = text
        .lines()
        .take(2_000)
        .filter(|l| {
            let t = l.trim();
            (t.starts_with('+') && t.contains("--"))
                || (t.starts_with('|') && t.matches('|').count() >= 3)
                || t.trim_start_matches('\t').contains('\t')
        })
        .count();
    hits >= 3
}

/// Put our part in front of the quoted mail of a reply or forward draft.
pub fn insert_before_quote(ours: &str, quoted: &str) -> String {
    if quoted.trim().is_empty() {
        return format!("<html><body>{ours}</body></html>");
    }
    let lower = quoted.to_ascii_lowercase();
    match lower
        .find("<body")
        .and_then(|b| lower[b..].find('>').map(|e| b + e + 1))
    {
        Some(at) => format!("{}<div>{ours}</div><br>{}", &quoted[..at], &quoted[at..]),
        None => format!("<div>{ours}</div><br>{quoted}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_picture_with_its_size_in_its_style_keeps_its_shape() {
        let page = for_render(Some("<img style='width:14in;height:5in' src='x'>"), "", &[]);
        assert!(page.contains(
            "img[style*=width][style*=height]{max-width:100%!important;height:auto!important}"
        ));
    }

    #[test]
    fn big_html_is_cut_before_a_row() {
        assert_eq!(trim_html("<p>a</p>", 100), ("<p>a</p>", false));
        let rows = "<tr><td>x</td></tr>".repeat(100);
        let (part, cut) = trim_html(&rows, 500);
        assert!(cut && part.len() <= 500 && part.ends_with("</tr>"));
        assert!(!trim_html(&"A".repeat(1000), 500).1);
        assert_eq!(close_tables("<table><tr><td><TABLE><tr>"), "</table></table>");
        assert_eq!(close_tables("<table></table>"), "");
    }

    #[test]
    fn plain_tables_get_a_fixed_font() {
        let table = "+--+--+\n| a | b |\n+--+--+\n";
        assert!(for_render(None, table, &[]).contains("monospace"));
        assert!(!for_render(None, "Hi,\n\nsee you | later\n", &[]).contains("monospace"));
        assert!(for_render(None, "a\tb\nc\td\ne\tf\n", &[]).contains("monospace"));
    }

    #[test]
    fn sup_and_sub_are_plain_text() {
        assert_eq!(html_to_text("<p>17<sup>,99</sup></p>").trim(), "17,99");
        assert_eq!(html_to_text("<p>17<sup><span>99</span></sup></p>").trim(), "1799");
        assert_eq!(html_to_text("<p>H<sub>2</sub>O</p>").trim(), "H2O");
        assert_eq!(html_to_text("<p>a<sup>b<sup>c</sup></sup>d</p>").trim(), "abcd");
        let rich: String = html_to_rich("<p>17<sup>,99</sup> EUR</p>")
            .iter()
            .flatten()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(rich.trim(), "17,99 EUR");
    }

    #[test]
    fn rich_lines_keep_styles_and_safe_links() {
        let lines = html_to_rich(
            "<p>Hi <b>bold</b> <i>it</i> <a href='https://x.com/a'>site</a> \
             <a href='javascript:alert(1)'>bad</a></p><script>evil()</script><img src='https://t/p.gif' alt='logo'>",
        );
        let spans: Vec<&Span> = lines.iter().flatten().collect();
        assert!(spans.iter().any(|s| s.bold && s.text.contains("bold")));
        assert!(spans.iter().any(|s| s.italic));
        assert!(
            spans
                .iter()
                .any(|s| s.link.as_deref() == Some("https://x.com/a"))
        );
        let bad = spans.iter().find(|s| s.text.contains("bad")).unwrap();
        assert_eq!(bad.link, None);
        assert!(!spans.iter().any(|s| s.text.contains("evil")));
    }

    #[test]
    fn markdown_becomes_html_without_raw_html() {
        let h = markdown_to_html(
            "**hi** <script>x()</script>\nline two\n\n[a](javascript:alert(1)) [b](https://ok.com)",
        );
        assert!(h.contains("<strong>hi</strong>"));
        assert!(!h.contains("<script") && !h.contains("x()"));
        let t = markdown_to_html(
            "<div style=\"margin-left:40px\">\n\n**in**\n\n</div>\n\n| a | b |\n|---|:-:|\n| 1 | 2 |",
        );
        assert!(t.contains("<div style=\"margin-left:40px\">"));
        assert!(t.contains("<strong>in</strong>"));
        assert!(t.contains("border-collapse") && t.contains("<td style=\"border:1px solid"));
        assert!(h.contains("<br />"));
        assert!(!h.contains("javascript"));
        assert!(h.contains("href=\"https://ok.com\""));
    }

    #[test]
    fn text_and_quotes() {
        assert_eq!(text_to_html("a<b\nc"), "a&lt;b<br>\nc");
        let q = insert_before_quote(
            "<p>me</p>",
            "<html><BODY class='x'><p>old</p></body></html>",
        );
        assert_eq!(
            q,
            "<html><BODY class='x'><div><p>me</p></div><br><p>old</p></body></html>"
        );
        assert!(insert_before_quote("x", "").contains("<body>x</body>"));
        assert!(html_to_text("<p>a</p><p>b</p>").contains('b'));
    }

    #[test]
    fn render_html_gets_inline_pictures_and_no_refresh() {
        let h = for_render(
            Some("<META HTTP-EQUIV='refresh' content='0;url=https://x'><img src=\"cid:logo@x\">"),
            "",
            &[("logo@x".into(), "data:image/png;base64,AA".into())],
        );
        assert!(h.starts_with("<style>"));
        assert!(h.contains("src=\"data:image/png;base64,AA\""));
        assert!(!h.to_ascii_lowercase().contains("http-equiv"));
        let t = for_render(None, "a<b", &[]);
        assert!(t.contains("a&lt;b"));
        let md =
            markdown_to_html("![x](cid:img1@r) ![y](javascript:alert(1)) ![z](https://x/y.png)");
        assert!(md.contains("src=\"cid:img1@r\""));
        assert!(!md.contains("javascript"));
        assert!(md.contains("src=\"https://x/y.png\""));
    }

    #[test]
    fn cid_needs_the_whole_id() {
        let h = replace_cid("<img src=\"cid:a@x2\"><img src=\"CID:a@x\">", "a@x", "DATA");
        assert_eq!(h, "<img src=\"cid:a@x2\"><img src=\"DATA\">");
        assert!(safe_link("https://x/\"onmouseover=1").is_none());
    }

    #[test]
    fn links_are_checked() {
        assert!(safe_link("https://a.b/c").is_some());
        assert!(safe_link("mailto:a@b.c").is_some());
        for bad in [
            "javascript:x",
            "data:text/html,x",
            "file:///etc/passwd",
            "https://a b",
        ] {
            assert!(safe_link(bad).is_none(), "{bad}");
        }
    }
}
