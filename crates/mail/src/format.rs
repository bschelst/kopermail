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
/// html2text makes a wider cell this wide.
const MAX_COLSPAN: usize = 1_048_576;
/// rows x columns of all the tables of a mail together, html2text keeps the widths of all columns for each row
const MAX_GRID: usize = 500_000;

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
    let lines = drawn(|room| plain_scripts_tree(&cfg, html, room).and_then(|t| cfg.render_to_lines(t, WRAP)));
    match lines {
        Some(lines) => lines
            .into_iter()
            .map(|line| {
                line.tagged_strings()
                    .filter(|t| !t.s.is_empty())
                    .map(|t| span(&t.s, &t.tag))
                    .collect()
            })
            .collect(),
        None => html_to_text(html)
            .lines()
            .map(|l| {
                vec![Span {
                    text: l.to_owned(),
                    ..Span::default()
                }]
            })
            .collect(),
    }
}

/// Plain text for quoting, agents and the search, links as footnotes.
pub fn html_to_text(html: &str) -> String {
    let cfg = html2text::config::with_decorator(crate::link_lines::LinkLines::new())
        .do_decorate()
        .link_footnotes(true);
    drawn(|room| plain_scripts_tree(&cfg, html, room).and_then(|t| cfg.render_to_string(t, WRAP)))
        .unwrap_or_default()
}

thread_local! {
    static DRAWING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For a panic hook: this crash is of the html of a mail and it is caught, see `drawn`.
pub fn is_drawing() -> bool {
    DRAWING.get()
}

/// html2text can crash on a table with odd cells, and anybody can send one. Then once more
/// without the tables, the text is what counts.
fn drawn<T>(draw: impl Fn(usize) -> Result<T, html2text::Error>) -> Option<T> {
    [MAX_GRID, 0].into_iter().find_map(|room| {
        DRAWING.set(true);
        let drawing = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw(room)));
        DRAWING.set(false);
        match drawing {
            Ok(Ok(t)) => Some(t),
            Ok(Err(e)) => {
                tracing::debug!("html render failed: {e}");
                None
            }
            Err(_) => {
                tracing::warn!("a mail with odd html crashed its drawing, room for tables was {room}");
                None
            }
        }
    })
}

/// Parses the html with `<sup>` and `<sub>` swapped for their content. html2text writes
/// them as "^{,99}" or as small digits, a price in a newsletter came out as "17^".
fn plain_scripts_tree<D: html2text::render::TextDecorator>(
    cfg: &html2text::config::Config<D>,
    html: &str,
    room: usize,
) -> Result<html2text::RenderTree, html2text::Error> {
    let dom = cfg.parse_html(cut(html).as_bytes())?;
    unwrap_scripts(&dom.document, room);
    cfg.dom_to_render_tree(&dom)
}

/// Lifts the children of every sup and sub in to its parent. A loop and no recursion,
/// a mail with very deep nesting can not blow the stack this way. The tables that do not fit
/// in `room` (rows x columns) become lines.
fn unwrap_scripts(root: &html2text::Handle, mut room: usize) {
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
            cap_spans(&kid);
            if foot_in_body(&kid) {
                // there are more rows now, and the ones of the foot were not looked at
                cap_spans(&kid);
            }
            let grid = grid_of(&kid);
            if grid > room {
                for g in out_of_the_table(&kid).into_iter().rev() {
                    queue.push_front(g);
                }
                continue;
            }
            room -= grid;
            kid.parent.set(Some(std::rc::Rc::downgrade(&node)));
            todo.push(kid.clone());
            kept.push(kid);
        }
        *node.children.borrow_mut() = kept;
    }
}

fn is_tag(h: &html2text::Handle, names: &[&str]) -> bool {
    matches!(&h.data, html2text::Element { name, .. } if names.contains(&&*name.local))
}

/// html2text leaves the foot of a table out, and the total of an invoice is there. Its rows
/// go at the end of the body. True when there was one.
fn foot_in_body(table: &html2text::Handle) -> bool {
    if !is_tag(table, &["table"]) {
        return false;
    }
    let mut kids = table.children.borrow_mut();
    let (feet, mut rest): (Vec<_>, Vec<_>) =
        std::mem::take(&mut *kids).into_iter().partition(|k| is_tag(k, &["tfoot"]));
    let rows: Vec<_> = feet.iter().flat_map(|f| std::mem::take(&mut *f.children.borrow_mut())).collect();
    if let Some(body) = rest.iter().rfind(|k| is_tag(k, &["tbody", "thead"])) {
        body.children.borrow_mut().extend(rows);
    } else if !rows.is_empty() {
        // only a foot: a body for it
        if let Some(body) = made("<table><tbody><tr></table>", "tbody") {
            *body.children.borrow_mut() = rows;
            rest.push(body);
        }
    }
    *kids = rest;
    !feet.is_empty()
}

/// The rows of a table in their order. Not of the tables inside it, they are looked at on
/// their own. And not the ones of a tfoot, html2text does not read them,
/// see `foot_in_body`.
fn rows_of(table: &html2text::Handle) -> Vec<html2text::Handle> {
    let mut rows = Vec::new();
    for kid in table.children.borrow().iter() {
        if is_tag(kid, &["tr"]) {
            rows.push(kid.clone());
        } else if is_tag(kid, &["tbody", "thead"]) {
            rows.extend(kid.children.borrow().iter().filter(|r| is_tag(r, &["tr"])).cloned());
        }
    }
    rows
}

/// How big html2text makes a table: the rows times the columns, 0 for all the rest. Counted
/// the way it does it: a column is each place where a cell ends, and a cell over more rows
/// shifts the cells under it. After `cap_spans`, so no cell hangs under the last row.
fn grid_of(table: &html2text::Handle) -> usize {
    if !is_tag(table, &["table"]) {
        return 0;
    }
    let rows = rows_of(table);
    let mut ends = std::collections::HashSet::new();
    let mut cells = 0usize;
    // cells of the rows above: (rows left, column, columns wide)
    let mut hanging: Vec<(usize, usize, usize)> = Vec::new();
    for row in &rows {
        let mut next = Vec::new();
        let mut above = std::mem::take(&mut hanging).into_iter().peekable();
        let mut col = 0usize;
        let mut hang = |(left, at, wide): (usize, usize, usize), col: &mut usize, next: &mut Vec<_>| {
            *col = col.saturating_add(wide);
            ends.insert(*col);
            cells += 1;
            if left > 1 {
                next.push((left - 1, at, wide));
            }
        };
        for cell in row.children.borrow().iter().filter(|c| is_tag(c, &["td", "th"])) {
            while let Some(h) = above.next_if(|h| h.1 <= col) {
                hang(h, &mut col, &mut next);
            }
            hang((span_of(cell, "rowspan"), col, span_of(cell, "colspan").min(MAX_COLSPAN)), &mut col, &mut next);
        }
        for h in above {
            hang(h, &mut col, &mut next);
        }
        if cells > MAX_GRID {
            return usize::MAX;
        }
        hanging = next;
    }
    ends.len().saturating_mul(rows.len())
}

fn span_of(cell: &html2text::Handle, name: &str) -> usize {
    let html2text::Element { attrs, .. } = &cell.data else { return 1 };
    let attrs = attrs.borrow();
    let span = attrs.iter().find(|a| &*a.name.local == name);
    span.and_then(|a| a.value.parse().ok()).unwrap_or(1).max(1)
}

/// What is in the cells of a table, without the table. Nobody reads one with that many
/// columns, and a mail with a few MB of them took all memory.
fn out_of_the_table(table: &html2text::Handle) -> Vec<html2text::Handle> {
    let br = made("<br>", "br");
    // the text before the table keeps its own line
    let mut out: Vec<_> = br.iter().cloned().collect();
    let mut todo = std::mem::take(&mut *table.children.borrow_mut());
    todo.reverse();
    while let Some(k) = todo.pop() {
        if !is_tag(&k, &["tbody", "thead", "tfoot", "tr", "td", "th"]) {
            out.push(k);
            continue;
        }
        let inner = std::mem::take(&mut *k.children.borrow_mut());
        // each cell on its own line, else 100 and 200 are read as 100200
        if is_tag(&k, &["td", "th"]) && !inner.is_empty() {
            todo.extend(br.clone());
        }
        todo.extend(inner.into_iter().rev());
    }
    out
}

/// The first `tag` in this html, html2text has no way to make a node.
fn made(html: &str, tag: &str) -> Option<html2text::Handle> {
    let dom = html2text::config::plain().parse_html(html.as_bytes()).ok()?;
    let mut todo = vec![dom.document.clone()];
    while let Some(k) = todo.pop() {
        if is_tag(&k, &[tag]) {
            return Some(k);
        }
        todo.extend(k.children.borrow().iter().cloned());
    }
    None
}

/// A cell over many rows makes a empty cell in every row under it. A mail of 90 KB with
/// thousands of those took gigabytes of memory, so a cell goes over `MAX_ROWSPAN` rows at most.
/// And not further than the last row, html2text can crash on a cell that hangs under it.
/// A cell of 0 columns is one column like in a browser, html2text makes it as wide as the table.
fn cap_spans(table: &html2text::Handle) {
    if !is_tag(table, &["table"]) {
        return;
    }
    let rows = rows_of(table);
    for (i, row) in rows.iter().enumerate() {
        for cell in row.children.borrow().iter() {
            let html2text::Element { attrs, .. } = &cell.data else { continue };
            for a in attrs.borrow_mut().iter_mut() {
                // too big for a number is too big too. What is no number (3px) html2text sees as one
                let big = !a.value.is_empty() && a.value.chars().all(|c| c.is_ascii_digit());
                let n = a.value.parse().unwrap_or(if big { usize::MAX } else { 1 }).max(1);
                let most = match &*a.name.local {
                    "rowspan" => MAX_ROWSPAN.min(rows.len() - i),
                    "colspan" => MAX_COLSPAN,
                    _ => continue,
                };
                a.value = n.min(most).to_string().into();
            }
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
    fn a_normal_rowspan_stays_like_it_is() {
        for (is, want) in [("2", "2"), ("30", "30"), ("31", "30"), ("99999999999999999999999", "30"), ("3px", "1"), ("", "1")] {
            let h = format!("<table><tr><td rowspan=\"{is}\">a</td></tr>{}</table>", "<tr></tr>".repeat(40));
            let dom = html2text::config::plain().parse_html(h.as_bytes()).unwrap();
            unwrap_scripts(&dom.document, MAX_GRID);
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
            unwrap_scripts(&dom.document, MAX_GRID);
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
    fn a_cell_of_no_columns_is_not_as_wide_as_the_table() {
        // each of them got its own place in the widths, over a GB for a mail under 4 MB
        let rows: String = (1..500).map(|k| format!("<tr>{}</tr>", "<td colspan=0>x".repeat(k))).collect();
        let html = format!("<table><tr><td colspan=1048576>top</tr>{rows}</table>");
        let dom = html2text::config::plain().parse_html(html.as_bytes()).unwrap();
        unwrap_scripts(&dom.document, MAX_GRID);
        let mut todo = vec![dom.document.clone()];
        let mut cells = 0;
        while let Some(k) = todo.pop() {
            if let html2text::Element { attrs, .. } = &k.data
                && is_tag(&k, &["td"])
            {
                cells += 1;
                assert!(attrs.borrow().iter().all(|a| &*a.value != "0"));
            }
            todo.extend(k.children.borrow().iter().cloned());
        }
        assert_eq!(cells, 1 + 499 * 500 / 2);
    }

    #[test]
    fn a_cell_that_hangs_under_the_table_does_not_crash() {
        let hang = "<table><tr><td colspan=3>one<td rowspan=2 colspan=2>two</tr></table>";
        for html in [hang.to_owned(), hang.replace("</table>", "<tfoot><tr><td>sum</table>")] {
            assert!(html_to_text(&html).contains("two"), "{html}");
            assert!(!html_to_rich(&html).is_empty());
        }
        // a cell over two rows that are there stays like that
        let two = "<table><tr><td rowspan=2>a<td>b</tr><tr><td>c</tr></table>";
        let dom = html2text::config::plain().parse_html(two.as_bytes()).unwrap();
        unwrap_scripts(&dom.document, MAX_GRID);
        let mut todo = vec![dom.document.clone()];
        let mut most = 0;
        while let Some(k) = todo.pop() {
            most = most.max(span_of(&k, "rowspan"));
            todo.extend(k.children.borrow().iter().cloned());
        }
        assert_eq!(most, 2);
    }

    #[test]
    fn the_foot_of_a_table_is_shown_as_its_last_row() {
        let row = |t: &str| format!("<tr><td>{t}</td><td>{t}</td></tr>");
        let html = format!("<table><tfoot>{}</tfoot><tbody>{}</tbody></table>", row("total"), row("screws"));
        let text = html_to_text(&html);
        assert!(text.find("screws").unwrap() < text.find("total").unwrap(), "{text}");
        assert_eq!(text.matches("total").count(), 2);
        // a foot alone, and one under a head
        assert!(html_to_text("<table><tfoot><tr><td>only</table>").contains("only"));
        assert!(html_to_text("<table><thead><tr><th>h</thead><tfoot><tr><td>sum</table>").contains("sum"));
        // a tall cell of the body stops where the body stops
        let tall = "<table><tbody><tr><td rowspan=9>a</tbody><tfoot><tr><td>sum</table>";
        let dom = html2text::config::plain().parse_html(tall.as_bytes()).unwrap();
        unwrap_scripts(&dom.document, MAX_GRID);
        let mut todo = vec![dom.document.clone()];
        while let Some(k) = todo.pop() {
            assert!(span_of(&k, "rowspan") == 1);
            todo.extend(k.children.borrow().iter().cloned());
        }
    }

    #[test]
    fn only_a_crash_of_the_drawing_is_known_as_that() {
        assert!(!is_drawing());
        // looked at outside, a assert in there is caught too
        let seen = std::cell::RefCell::new(Vec::new());
        let crashed = drawn(|_| -> Result<(), html2text::Error> {
            seen.borrow_mut().push(is_drawing());
            panic!("odd html")
        });
        assert!(crashed.is_none() && !is_drawing());
        assert_eq!(seen.into_inner(), [true, true]);
    }

    #[test]
    fn no_odd_table_crashes() {
        // always the same row of numbers, so a failure comes back
        let mut seed = 7u64;
        let mut pick = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let bits = [
            "<table>", "</table>", "<tr>", "<tr>", "</tr>", "<tbody>", "<thead>", "<tfoot>", "<sup>", "</sup>", "text", "<p>",
            "<caption>", "<col span=3>", "<td>", "<td>x", "<th>y", "<td rowspan=2>", "<td rowspan=0>", "<td rowspan=9>",
            "<td colspan=0>z", "<td colspan=3>", "<td colspan=2 rowspan=3>w", "<td colspan=99999999>", "<td rowspan=-1>",
        ];
        for _ in 0..3000 {
            let html: String = (0..4 + pick(30)).map(|_| bits[pick(bits.len())]).collect();
            let html = format!("<table><tr>{html}");
            // a crash in it would stop the test
            assert!(html_to_text(&html).len() < 100_000, "{html}");
            assert!(html_to_rich(&html).len() < 5000, "{html}");
        }
    }

    #[test]
    fn a_mail_that_crashes_the_drawing_still_shows_its_text() {
        let html = "<table><tr><th>y<td colspan=2 rowspan=3>w<td rowspan=-1><td colspan=99999999>text</sup></tr>\
            <td colspan=2 rowspan=3>w</sup><td rowspan=-1><th>y<td rowspan=2><td colspan=0>z<td rowspan=0><thead><td rowspan=-1>";
        // when this one works html2text is repaired, then an other mail is needed here
        let cfg = html2text::config::plain();
        let straight = std::panic::catch_unwind(|| {
            let tree = plain_scripts_tree(&cfg, html, MAX_GRID).unwrap();
            cfg.render_to_string(tree, WRAP).is_ok()
        });
        assert!(straight.is_err());
        let text = html_to_text(html);
        assert!(["y", "w", "text", "z"].iter().all(|w| text.contains(w)), "{text}");
        assert!(html_to_rich(html).iter().flatten().any(|s| s.text.contains("text")));
    }

    #[test]
    fn many_big_tables_together_have_one_limit() {
        // 60 x 60 is small, 300 of them in each other hold their widths all at once
        let row = format!("<tr>{}</tr>", "<td>".repeat(60)).repeat(59);
        let tables = |n: usize| {
            let start = format!("<table><tr>{}<td>", "<td>".repeat(59));
            format!("{}word{}", start.repeat(n), format!("</td></tr>{row}</table>").repeat(n))
        };
        let left = |html: &str| {
            let dom = html2text::config::plain().parse_html(html.as_bytes()).unwrap();
            unwrap_scripts(&dom.document, MAX_GRID);
            let mut todo = vec![dom.document.clone()];
            let mut all = 0;
            while let Some(k) = todo.pop() {
                all += grid_of(&k);
                todo.extend(k.children.borrow().iter().cloned());
            }
            all
        };
        assert_eq!(left(&tables(3)), 3 * 3600);
        let all = left(&tables(300));
        assert!(all > MAX_GRID / 2 && all <= MAX_GRID, "{all}");
    }

    #[test]
    fn a_table_of_many_wide_rows_loses_its_layout_and_not_its_text() {
        let table = |w: usize, r: usize| {
            let wide = format!("<tr>{}</tr>", "<td>".repeat(w));
            format!("<table>{wide}{}</table>", "<tr><td colspan=99999><p>word</p></td></tr>".repeat(r))
        };
        let grid = |h: &str| {
            let dom = html2text::config::plain().parse_html(h.as_bytes()).unwrap();
            let mut todo = vec![dom.document.clone()];
            let mut most = 0;
            while let Some(k) = todo.pop() {
                cap_spans(&k);
                most = most.max(grid_of(&k));
                todo.extend(k.children.borrow().iter().cloned());
            }
            most
        };
        // a long normal table, and one cell that says it is very wide
        assert_eq!(grid(&format!("<table>{}</table>", "<tr><td>a<td>b</tr>".repeat(3000))), 6000);
        // a title over all of them is one column more, not a hundred
        let title = "<tr><td colspan=100>t</tr>";
        assert_eq!(grid(&format!("<table>{title}{}</table>", "<tr><td>a<td>b</tr>".repeat(2999))), 9000);
        // tall cells push the ones under them to the side: 30 x 100 columns
        let tall = format!("<tr>{}</tr>", "<td rowspan=30>".repeat(100)).repeat(30);
        assert_eq!(grid(&format!("<table>{tall}</table>")), 3000 * 30);
        // html2text does not read a foot, so the tall cell goes on in the row after it
        let foot = "<tbody><tr><td rowspan=2 colspan=7></tbody><tfoot><tr></tfoot><tbody><tr><td></tbody>";
        assert_eq!(grid(&format!("<table>{foot}</table>")), 2 * 2);
        // wider than html2text goes, the cells after it still count
        let wide = format!("<tr><td colspan={}>{}</tr>", usize::MAX, "<td>".repeat(100));
        assert_eq!(grid(&format!("<table>{wide}</table>")), 101);
        assert!(grid(&format!("<table>{}</table>", tall.repeat(6))) > MAX_GRID);
        assert_eq!(grid("<table><tr><td colspan=99999>a</td></tr></table>"), 1);
        let big = table(1000, 1000);
        assert!(grid(&big) > MAX_GRID);
        assert_eq!(html_to_text(&big).matches("word").count(), 1000);
        let sums = format!("<table>{}</table>", "<tr>".to_owned() + &"<td>100<td>200".repeat(400) + "</tr>").replace("</table>", &format!("{}</table>", "<tr><td>7</td></tr>".repeat(1000)));
        let text = html_to_text(&sums);
        assert!(text.contains("100\n200") && !text.contains("100200"));
        let text = html_to_text(&format!("<div>9{}</div>", sums.replace("<td>100", "<td>555")));
        assert!(text.contains("555") && !text.contains("9555"));
        // a table around it stays, also the text after it
        let inside = format!("<table><tr><td>before{big}after</td></tr></table>");
        let text = html_to_text(&inside);
        assert!(text.contains("before") && text.contains("after") && text.contains("word"));
        // 2 MB of it, the widths alone would be tens of GB
        let rich = html_to_rich(&table(200_000, 20_000));
        assert!(rich.len() >= 20_000);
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
