// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Html in and out. Received html is turned into styled text lines, nothing of it runs
//! and no remote image is loaded. Written mail is markdown that becomes html on send.

use std::collections::HashMap;

use html2text::render::RichAnnotation;
use outlook_core::text::html_escape as escape;
use pulldown_cmark::{Event, Options, Parser, html};

/// html2text wraps at this many columns, gpui wraps again to the pane width
const WRAP: usize = 160;
const MAX_HTML: usize = 4 * 1024 * 1024;
const MAX_URL: usize = 2048;
const MAX_ROWSPAN: usize = 30;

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
    let cfg = html2text::config::with_decorator(crate::link_lines::LinkLines::new())
        .do_decorate()
        .link_footnotes(true);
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
            cap_rows(&kid);
            kid.parent.set(Some(std::rc::Rc::downgrade(&node)));
            todo.push(kid.clone());
            kept.push(kid);
        }
        *node.children.borrow_mut() = kept;
    }
}

/// A cell over many rows makes a empty cell in every row under it. A mail of 90 KB with
/// thousands of those took gigabytes of memory, so a cell goes over `MAX_ROWSPAN` rows at most.
fn cap_rows(h: &html2text::Handle) {
    let html2text::Element { attrs, .. } = &h.data else { return };
    for a in attrs.borrow_mut().iter_mut().filter(|a| &*a.name.local == "rowspan") {
        // too big for a number is too big too. What is no number (3px) html2text sees as one row
        let big = match a.value.parse::<usize>() {
            Ok(n) => n > MAX_ROWSPAN,
            Err(_) => !a.value.is_empty() && a.value.chars().all(|c| c.is_ascii_digit()),
        };
        if big {
            a.value = MAX_ROWSPAN.to_string().into();
        }
    }
}

/// Plain text as html, line breaks kept.
pub fn text_to_html(text: &str) -> String {
    escape(text).replace("\r\n", "\n").replace('\n', "<br>\n")
}

/// What the user typed (markdown) as html. Inline html the user typed stays when it is
/// safe layout, cleaned by `sanitize` over the whole result; scripts, event handlers and
/// css that can load something are dropped.
pub fn markdown_to_html(md: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    // every line break the user typed is a real one, like in outlook
    let events = Parser::new_ext(md, opts).map(|ev| match ev {
        Event::SoftBreak => Event::HardBreak,
        other => other,
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    // one sanitizer pass over the whole html, so a tag that opened in one piece and
    // closed in another is seen whole
    let clean = crate::sanitize::sanitize(&out);
    // a link to javascript: or data: gets no href at all, a picture only cid or web
    table_borders(&strip_bad_srcs(&strip_bad_hrefs(&clean)))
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

/// A mail with its pictures in it never gets bigger than this. One picture that is in the
/// text a thousand times is a thousand copies of it, the ones over it stay empty.
pub const MAX_WITH_PICTURES: usize = 64 * 1024 * 1024;

/// No real content id is longer, a longer one is not looked up.
const MAX_CID: usize = 1024;

/// Every `cid:<id>` (any case) of which `data` knows the id (it gets it in lower case)
/// becomes what that gives, only where the id ends there: `cid:a@x` must not hit
/// `cid:a@x2`. One pass over the html for all pictures, at most `max` bytes come out.
pub fn replace_cids<'a>(html: &str, data: impl Fn(&str) -> Option<&'a str>, max: usize) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    let mut at = 0;
    let mut stop = 0;
    while let Some(i) = lower[at..].find("cid:") {
        let from = at + i;
        // the end is searched once and good for every cid: before it, else a text of only
        // `cid:` is read to its end again for each of them
        if stop < from + 4 {
            stop = lower[from + 4..]
                .find(|c: char| "\"'()<> \t\r\n".contains(c))
                .map_or(lower.len(), |n| from + 4 + n);
        }
        let id = &lower[from + 4..stop];
        let whole = (id.len() <= MAX_CID).then_some(id.len());
        // an id can be before a &quot; or a ; too
        let ends = id
            .char_indices()
            .filter(|(_, c)| !c.is_ascii_alphanumeric() && !"@._-".contains(*c))
            .map(|(n, _)| n)
            .take(16);
        let hit = whole.into_iter().chain(ends).find_map(|n| data(&id[..n]).map(|url| (n, url)));
        at = from + 4;
        if let Some((n, url)) = hit
            && out.len() + url.len() + (html.len() - last) <= max
        {
            out.push_str(&html[last..from]);
            out.push_str(url);
            at += n;
            last = at;
        }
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
    if !inline.is_empty() {
        let mut pictures: HashMap<String, &str> = HashMap::new();
        for (cid, data) in inline.iter().filter(|(cid, _)| !cid.is_empty()) {
            pictures.entry(cid.to_ascii_lowercase()).or_insert(data);
        }
        body = replace_cids(&body, |id| pictures.get(id).copied(), MAX_WITH_PICTURES);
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
    fn a_link_can_not_bring_escape_codes_in_the_text() {
        // the address of a link comes back as footnote, that one was not filtered
        let t = html_to_text("<p><a href=\"https://example.com/&#27;]0;x&#7;y\">here</a></p>");
        assert!(t.contains("here") && t.contains("https://example.com/"), "{t:?}");
        assert!(!t.chars().any(|c| c.is_control() && c != '\n'), "{t:?}");
    }

    #[test]
    fn a_normal_or_odd_rowspan_stays_like_it_is() {
        for (is, want) in [("2", "2"), ("30", "30"), ("31", "30"), ("99999999999999999999999", "30"), ("3px", "3px"), ("", "")] {
            let h = format!("<table><tr><td rowspan=\"{is}\">a</td></tr></table>");
            let dom = html2text::config::plain().parse_html(h.as_bytes()).unwrap();
            unwrap_scripts(&dom.document);
            let mut todo = vec![dom.document.clone()];
            let mut got = None;
            while let Some(k) = todo.pop() {
                if let html2text::Element { attrs, .. } = &k.data {
                    got = got.or(attrs.borrow().first().map(|a| a.value.to_string()));
                }
                todo.extend(k.children.borrow().iter().cloned());
            }
            assert_eq!(got.as_deref(), Some(want), "{is}");
        }
    }

    #[test]
    fn a_table_of_tall_cells_stays_small() {
        let n = 1000;
        let cells = |f: &dyn Fn(usize) -> usize| -> String {
            (0..n).map(|i| format!("<td rowspan={}>a</td>", f(i))).collect()
        };
        let under = format!("<table><tr>{}</tr></table>", cells(&|i| i + 2));
        let empty_rows = "<tr></tr>".repeat(n);
        let beside = format!("<table><tr>{}</tr>{empty_rows}</table>", cells(&|_| n));
        for h in [under, beside] {
            let dom = html2text::config::plain().parse_html(h.as_bytes()).unwrap();
            unwrap_scripts(&dom.document);
            let mut todo = vec![dom.document.clone()];
            while let Some(k) = todo.pop() {
                if let html2text::Element { attrs, .. } = &k.data {
                    assert!(attrs.borrow().iter().all(|a| a.value.parse::<usize>().unwrap() <= MAX_ROWSPAN));
                }
                todo.extend(k.children.borrow().iter().cloned());
            }
            // without the cap this is thousands of times as long
            assert!(html_to_text(&h).len() < 400 * h.len());
        }
    }

    #[test]
    fn a_link_with_a_question_mark_still_opens() {
        let t = html_to_text("<p><a href=\"https://example.com/n?u=1&amp;c=a%20b#top\">here</a></p>");
        assert!(t.ends_with("[1]: https://example.com/n?u=1&c=a%20b#top\n"), "{t:?}");
    }

    #[test]
    fn a_table_with_crazy_spans_does_not_crash() {
        for span in ["0", "18446744073709551615", "4294967295"] {
            let h = format!("<table><tr><td colspan={span} rowspan={span}>a</td><td>b</td></tr></table>");
            let _ = html_to_text(&h);
            let _ = html_to_rich(&h);
        }
    }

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
        assert!(h.contains("<br>"));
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
        let one = |html: &str| replace_cids(html, |id| (id == "a@x").then_some("DATA"), 1000);
        let h = one("<img src=\"cid:a@x2\"><img src=\"CID:a@x\">");
        assert_eq!(h, "<img src=\"cid:a@x2\"><img src=\"DATA\">");
        // in a style, and at the end of the text
        assert_eq!(one("url(cid:a@x) &quot;cid:a@x&quot; é cid:a@x"), "url(DATA) &quot;DATA&quot; é DATA");
        assert_eq!(one("<img src=CID:A@X><img src='cid:b'>"), "<img src=DATA><img src='cid:b'>");
        assert_eq!(one("cid:cid:a@x cid:"), "cid:DATA cid:");
        assert!(safe_link("https://x/\"onmouseover=1").is_none());
    }

    #[test]
    fn a_text_of_only_cids_is_quick() {
        let many = "cid:".repeat(500_000);
        let at = std::time::Instant::now();
        assert_eq!(replace_cids(&many, |_| None, MAX_WITH_PICTURES), many);
        assert!(at.elapsed().as_secs() < 20);
        // too long for an id, the part before the limit is not taken for one
        let long = format!("cid:a{}", "b".repeat(MAX_CID * 2));
        assert_eq!(replace_cids(&long, |_| Some("X"), 1 << 20), long);
    }

    #[test]
    fn one_picture_many_times_stops_somewhere() {
        let html = "<img src=\"cid:a\">".repeat(100);
        let data = "D".repeat(500);
        let h = replace_cids(&html, |id| (id == "a").then_some(data.as_str()), 10_000);
        assert!(h.len() <= 10_000 && h.len() > 9_000, "{}", h.len());
        assert_eq!(h.matches("<img").count(), 100);
        assert!(h.ends_with("<img src=\"cid:a\">"));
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
