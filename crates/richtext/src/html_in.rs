// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Html (a draft, a signature, a template, pasted mail) into the document model. Only
//! what the editor can show is kept: block kinds, alignment, indent and the inline styles.
//! A data table becomes a table of cells (see `grid_ok`), a layout table of a
//! newsletter a paragraph per row like before. Remote pictures are left out, unless
//! the caller gives a content id for them (`from_html_with`, a reply quote whose web
//! pictures are fetched and sent along).

use std::collections::HashMap;

use html5ever::parse_document;
use html5ever::tendril::TendrilSink as _;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use crate::model::{Align, Block, Cell, Doc, Kind, Run, Style};
use crate::table::{MAX_COLS, MAX_ROWS};

const MAX_DEPTH: usize = 200;
const SKIP: [&str; 9] = [
    "script", "style", "head", "title", "meta", "link", "iframe", "object", "noscript",
];
const BLOCKS: [&str; 19] = [
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "li",
    "ul",
    "ol",
    "table",
    "tr",
    "pre",
    "section",
    "article",
    "center",
    "dl",
];

#[derive(Clone, Copy, Default)]
struct Ctx {
    kind: Kind,
    align: Align,
    indent: u8,
    /// inside pre, white space stays
    pre: bool,
    /// inside a cell of a table that is kept as a table
    cell: Option<Cell>,
    /// inside a table that stays text: tables in there stay text too
    in_table: bool,
}

struct Builder {
    blocks: Vec<Block>,
    cur: Block,
    lists: Vec<Kind>,
    /// web picture address -> the content id it gets
    web: HashMap<String, String>,
    /// id for the next table
    next_table: u32,
}

/// longest picture address that is taken, a longer one is no picture of a mail
const MAX_URL: usize = 4096;

/// An https address of a picture, None for anything else (http, data:, cid:...).
fn https_src(src: &str) -> Option<&str> {
    let u = src.trim();
    let ok = u.len() > 8
        && u.len() <= MAX_URL
        // `get`: byte 8 can be in the middle of a letter
        && u.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        && !u.chars().any(|c| c.is_control() || c.is_whitespace());
    ok.then_some(u)
}

/// a tracking pixel: 1 by 1 (or 0) in its width or height attribute
fn is_pixel(node: &Handle) -> bool {
    ["width", "height"].iter().any(|a| {
        attr(node, a)
            .and_then(|v| v.trim().trim_end_matches("px").parse::<u32>().ok())
            .is_some_and(|n| n <= 1)
    })
}

fn parse_color(v: &str) -> Option<u32> {
    let v = v.trim().to_ascii_lowercase();
    if let Some(hex) = v.strip_prefix('#') {
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        return match hex.len() {
            6 => u32::from_str_radix(hex, 16).ok(),
            3 => {
                let n = u32::from_str_radix(hex, 16).ok()?;
                let (r, g, b) = ((n >> 8) & 0xf, (n >> 4) & 0xf, n & 0xf);
                Some((r * 17) << 16 | (g * 17) << 8 | (b * 17))
            }
            _ => None,
        };
    }
    if let Some(inner) = v.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let p: Vec<u32> = inner
            .split(',')
            .filter_map(|x| x.trim().parse::<f32>().ok())
            .map(|x| x.clamp(0., 255.) as u32)
            .collect();
        return (p.len() == 3).then(|| p[0] << 16 | p[1] << 8 | p[2]);
    }
    Some(match v.as_str() {
        "black" => 0x000000,
        "white" => 0xffffff,
        "red" => 0xff0000,
        "green" => 0x008000,
        "blue" => 0x0000ff,
        "yellow" => 0xffff00,
        "gray" | "grey" => 0x808080,
        "orange" => 0xffa500,
        "purple" => 0x800080,
        "navy" => 0x000080,
        "maroon" => 0x800000,
        _ => return None,
    })
}

/// "12pt", "16px", "1.2em" (of 11pt) to points.
#[allow(clippy::question_mark)]
fn parse_size(v: &str) -> Option<u16> {
    let v = v.trim().to_ascii_lowercase();
    let num = |s: &str| {
        s.trim()
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.)
    };
    let pt = if let Some(n) = v.strip_suffix("pt") {
        num(n)?
    } else if let Some(n) = v.strip_suffix("px") {
        num(n)? * 0.75
    } else if let Some(n) = v.strip_suffix("em") {
        num(n)? * 11.
    } else {
        return None;
    };
    Some(pt.round().clamp(6., 96.) as u16)
}

fn px(v: &str) -> Option<f32> {
    v.trim()
        .strip_suffix("px")
        .and_then(|n| n.trim().parse().ok())
}

fn attr(node: &Handle, name: &str) -> Option<String> {
    if let NodeData::Element { attrs, .. } = &node.data {
        attrs
            .borrow()
            .iter()
            .find(|a| a.name.local.to_string().eq_ignore_ascii_case(name))
            .map(|a| a.value.to_string())
    } else {
        None
    }
}

fn css(node: &Handle) -> Vec<(String, String)> {
    attr(node, "style")
        .map(|s| {
            s.split(';')
                .filter_map(|d| {
                    let (k, v) = d.split_once(':')?;
                    Some((k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Tags where a background colour is a marker on the text itself.
const HIGHLIGHT_TAGS: [&str; 12] = [
    "span", "font", "mark", "b", "strong", "i", "em", "u", "a", "s", "code", "small",
];

/// Light text without its own background: the dark block behind it is gone now
/// (see `HIGHLIGHT_TAGS`), so white on the white page. Then the normal colour.
fn readable(style: &Style) -> Style {
    let light = style.color.is_some_and(|c| {
        let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
        // rough luma, good enough to tell white-ish from the rest
        (r * 299 + g * 587 + b * 114) / 1000 > 200
    });
    if light && style.highlight.is_none() {
        Style {
            color: None,
            ..style.clone()
        }
    } else {
        style.clone()
    }
}

fn inline_style(tag: &str, node: &Handle, parent: &Style) -> Style {
    let mut s = parent.clone();
    match tag {
        "b" | "strong" => s.bold = true,
        "i" | "em" | "cite" => s.italic = true,
        "u" | "ins" => s.underline = true,
        "s" | "strike" | "del" => s.strike = true,
        "code" | "tt" | "kbd" => s.font = Some("Courier New".into()),
        "a" => s.link = attr(node, "href").and_then(|u| crate::html_out::safe_url(&u)),
        "font" => {
            if let Some(c) = attr(node, "color").and_then(|c| parse_color(&c)) {
                s.color = Some(c);
            }
            if let Some(f) = attr(node, "face") {
                s.font = Some(f);
            }
            if let Some(n) = attr(node, "size").and_then(|n| n.trim().parse::<usize>().ok()) {
                const SIZES: [u16; 7] = [8, 10, 12, 14, 18, 24, 36];
                s.size = Some(SIZES[n.clamp(1, 7) - 1]);
            }
        }
        _ => {}
    }
    for (k, v) in css(node) {
        let lv = v.to_ascii_lowercase();
        match k.as_str() {
            "color" => s.color = parse_color(&v).or(s.color),
            // only on inline tags. A dark body or table cell of a newsletter became a
            // black bar behind every line of the quote, also our own From/Sent lines
            "background-color" | "background" if HIGHLIGHT_TAGS.contains(&tag) => {
                s.highlight = parse_color(&v).or(s.highlight)
            }
            "font-size" => s.size = parse_size(&v).or(s.size),
            "font-family" => s.font = Some(v.replace('"', "'")),
            "font-weight" => s.bold = lv == "bold" || lv.parse::<u32>().is_ok_and(|n| n >= 600),
            "font-style" => s.italic = lv == "italic",
            "text-decoration" | "text-decoration-line" => {
                s.underline |= lv.contains("underline");
                s.strike |= lv.contains("line-through");
            }
            _ => {}
        }
    }
    s
}

/// The text under a node without layout. A loop and no recursion, for very deep html.
fn deep_text(node: &Handle) -> String {
    let mut out = String::new();
    let mut todo = vec![node.clone()];
    while let Some(n) = todo.pop() {
        match &n.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            NodeData::Element { name, .. } => {
                let tag = name.local.to_string().to_ascii_lowercase();
                if SKIP.contains(&tag.as_str()) {
                    continue;
                }
                if tag == "br" || BLOCKS.contains(&tag.as_str()) {
                    out.push(' ');
                }
            }
            _ => {}
        }
        todo.extend(n.children.borrow().iter().rev().cloned());
    }
    out
}

impl Builder {
    fn new_block(ctx: Ctx) -> Block {
        Block {
            kind: ctx.kind,
            align: ctx.align,
            indent: ctx.indent,
            runs: Vec::new(),
            cell: ctx.cell,
        }
    }

    /// End the block being built. Empty ones only count when `force` (a <br>).
    fn flush(&mut self, ctx: Ctx, force: bool) {
        if let Some(last) = self.cur.runs.last_mut()
            && !ctx.pre
        {
            let trimmed = last.text.trim_end().len();
            last.text.truncate(trimmed);
        }
        self.cur.runs.retain(|r| !r.text.is_empty());
        let done = std::mem::replace(&mut self.cur, Self::new_block(ctx));
        if !done.runs.is_empty() || force {
            self.blocks.push(done);
        }
    }

    fn text(&mut self, raw: &str, style: &Style, ctx: Ctx) {
        if ctx.pre {
            for (i, line) in raw.split('\n').enumerate() {
                if i > 0 {
                    self.flush(ctx, true);
                }
                self.push(line.replace('\t', "    "), style);
            }
            return;
        }
        let mut t = String::with_capacity(raw.len());
        let mut space = self.cur.runs.last().is_none_or(|r| r.text.ends_with(' '));
        for c in raw.chars() {
            if c.is_whitespace() && c != '\u{a0}' {
                if !space {
                    t.push(' ');
                }
                space = true;
            } else {
                t.push(if c == '\u{a0}' { ' ' } else { c });
                space = false;
            }
        }
        self.push(t, style);
    }

    fn push(&mut self, text: String, style: &Style) {
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control() && *c != crate::IMAGE_CHAR)
            .collect();
        if !clean.is_empty() {
            self.cur.runs.push(Run {
                text: clean,
                style: readable(style),
            });
        }
    }

    fn walk(&mut self, node: &Handle, style: &Style, ctx: Ctx, depth: usize) {
        if depth > MAX_DEPTH {
            // only the layout stops here, the words stay
            self.text(&deep_text(node), style, ctx);
            return;
        }
        match &node.data {
            NodeData::Text { contents } => self.text(&contents.borrow(), style, ctx),
            NodeData::Element { name, .. } => {
                let tag = name.local.to_string().to_ascii_lowercase();
                if SKIP.contains(&tag.as_str()) {
                    return;
                }
                if tag == "br" {
                    self.flush(ctx, true);
                    return;
                }
                if tag == "img" {
                    let src = attr(node, "src").unwrap_or_default();
                    let cid = src
                        .strip_prefix("cid:")
                        .map(str::to_owned)
                        .or_else(|| https_src(&src).and_then(|u| self.web.get(u).cloned()));
                    if let Some(cid) = cid {
                        self.cur.runs.push(Run {
                            text: crate::IMAGE_CHAR.to_string(),
                            style: Style {
                                image: Some(cid),
                                image_fx: attr(node, "data-kfx")
                                    .and_then(|v| crate::ImageFx::from_attr(&v)),
                                // a logo in a link stays a link
                                link: style.link.clone(),
                                ..Style::default()
                            },
                        });
                    }
                    return;
                }
                if tag == "table" && ctx.cell.is_none() && !ctx.in_table && grid_ok(node) {
                    self.table(node, style, ctx, depth);
                    return;
                }
                if matches!(tag.as_str(), "td" | "th") && !self.cur.runs.is_empty() {
                    self.push("  ".into(), style);
                }
                let style = inline_style(&tag, node, style);
                if BLOCKS.contains(&tag.as_str()) {
                    self.flush(ctx, false);
                    let inner = self.block_ctx(&tag, node, ctx);
                    if matches!(tag.as_str(), "ul" | "ol") {
                        self.lists.push(if tag == "ul" {
                            Kind::Bullet
                        } else {
                            Kind::Numbered
                        });
                    }
                    self.cur = Self::new_block(inner);
                    self.children(node, &style, inner, depth);
                    self.flush(ctx, false);
                    if matches!(tag.as_str(), "ul" | "ol") {
                        self.lists.pop();
                    }
                } else {
                    self.children(node, &style, ctx, depth);
                }
            }
            _ => self.children(node, style, ctx, depth),
        }
    }

    /// A table kept as a table: every td or th its own cell. A colspan takes its
    /// columns, the text sits in the first one. Rowspan is not done.
    fn table(&mut self, node: &Handle, style: &Style, ctx: Ctx, depth: usize) {
        self.flush(ctx, false);
        let id = self.next_table;
        self.next_table = self.next_table.saturating_add(1);
        for (r, tr) in rows_of(node).iter().take(MAX_ROWS).enumerate() {
            let mut col = 0;
            for td in cells_of(tr) {
                if col >= MAX_COLS {
                    break;
                }
                let tag = tag_of(&td);
                let base = Ctx {
                    cell: Some(Cell {
                        table: id,
                        row: r as u16,
                        col: col as u16,
                    }),
                    ..Ctx::default()
                };
                let inner = self.block_ctx(&tag, &td, base);
                let mut st = inline_style(&tag, &td, style);
                if tag == "th" {
                    st.bold = true;
                }
                let before = self.blocks.len();
                self.cur = Self::new_block(inner);
                self.children(&td, &st, inner, depth + 1);
                self.flush(inner, false);
                if self.blocks.len() == before {
                    self.blocks.push(Self::new_block(inner));
                }
                col += span(&td);
            }
        }
        self.cur = Self::new_block(ctx);
    }

    fn children(&mut self, node: &Handle, style: &Style, ctx: Ctx, depth: usize) {
        for c in node.children.borrow().iter() {
            self.walk(c, style, ctx, depth + 1);
        }
    }

    fn block_ctx(&self, tag: &str, node: &Handle, parent: Ctx) -> Ctx {
        let mut c = parent;
        match tag {
            "h1" => c.kind = Kind::Heading(1),
            "h2" => c.kind = Kind::Heading(2),
            "h3" | "h4" | "h5" | "h6" => c.kind = Kind::Heading(3),
            "blockquote" => c.kind = Kind::Quote,
            "li" => c.kind = self.lists.last().copied().unwrap_or(Kind::Bullet),
            "ul" | "ol" => {
                if !self.lists.is_empty() {
                    c.indent = (c.indent + 1).min(crate::model::MAX_INDENT);
                }
            }
            "pre" => c.pre = true,
            "table" => c.in_table = true,
            "center" => c.align = Align::Center,
            "p" | "div" if !matches!(parent.kind, Kind::Bullet | Kind::Numbered | Kind::Quote) => {
                c.kind = Kind::Paragraph
            }
            _ => {}
        }
        if let Some(a) = attr(node, "align") {
            c.align = align_of(&a).unwrap_or(c.align);
        }
        for (k, v) in css(node) {
            match k.as_str() {
                "text-align" => c.align = align_of(&v).unwrap_or(c.align),
                "margin-left" | "padding-left" if tag != "blockquote" => {
                    if let Some(p) = px(&v) {
                        let steps = (p / 40.)
                            .round()
                            .clamp(0., f32::from(crate::model::MAX_INDENT))
                            as u8;
                        c.indent = parent
                            .indent
                            .saturating_add(steps)
                            .min(crate::model::MAX_INDENT);
                    }
                }
                _ => {}
            }
        }
        c
    }
}

fn tag_of(node: &Handle) -> String {
    match &node.data {
        NodeData::Element { name, .. } => name.local.to_string().to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn elements(node: &Handle) -> impl Iterator<Item = Handle> + '_ {
    node.children
        .borrow()
        .iter()
        .filter(|c| matches!(c.data, NodeData::Element { .. }))
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
}

/// The tr of a table, also those in thead, tbody and tfoot.
fn rows_of(table: &Handle) -> Vec<Handle> {
    let mut out = Vec::new();
    for c in elements(table) {
        match tag_of(&c).as_str() {
            "tr" => out.push(c),
            "thead" | "tbody" | "tfoot" => out.extend(elements(&c).filter(|r| tag_of(r) == "tr")),
            _ => {}
        }
    }
    out
}

fn cells_of(tr: &Handle) -> Vec<Handle> {
    elements(tr)
        .filter(|c| matches!(tag_of(c).as_str(), "td" | "th"))
        .collect()
}

/// columns a cell takes, colspan within the limits
fn span(td: &Handle) -> usize {
    attr(td, "colspan")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, MAX_COLS)
}

/// A border that shows: border="1" or a css border that is not none or 0.
fn has_border(node: &Handle) -> bool {
    let attr_border = attr(node, "border")
        .is_some_and(|v| v.trim().parse::<u32>().map_or(!v.trim().is_empty(), |n| n > 0));
    attr_border
        || css(node).iter().any(|(k, v)| {
            let v = v.trim().to_ascii_lowercase();
            k.starts_with("border")
                && k != "border-collapse"
                && k != "border-spacing"
                && !v.contains("none")
                && !v.contains("hidden")
                && !v.starts_with('0')
        })
}

/// A table somewhere inside `node`, it is looked for not deeper than MAX_DEPTH.
fn has_inner_table(node: &Handle) -> bool {
    let mut todo: Vec<(Handle, usize)> = elements(node).map(|c| (c, 0)).collect();
    while let Some((n, depth)) = todo.pop() {
        if tag_of(&n) == "table" {
            return true;
        }
        if depth < MAX_DEPTH {
            todo.extend(elements(&n).map(|c| (c, depth + 1)));
        }
    }
    false
}

/// Is this a table of data, to keep as a table? Newsletters build their page out of
/// tables: those are nested, one big cell, role=presentation or have no border. Only
/// a table that fits the limits, has no table inside and shows a border, has th
/// cells, or comes bare without any attribute (as the layout helper writes it).
fn grid_ok(table: &Handle) -> bool {
    if attr(table, "role").is_some_and(|r| r.trim().eq_ignore_ascii_case("presentation")) {
        return false;
    }
    let rows = rows_of(table);
    if rows.is_empty() || rows.len() > MAX_ROWS {
        return false;
    }
    let mut cols = 0;
    let mut th = false;
    let mut border = has_border(table);
    for tr in &rows {
        let mut n = 0;
        for td in cells_of(tr) {
            n += span(&td);
            th |= tag_of(&td) == "th";
            border = border || has_border(&td);
        }
        cols = cols.max(n);
    }
    if cols == 0 || cols > MAX_COLS || (rows.len() == 1 && cols == 1) {
        return false;
    }
    if has_inner_table(table) {
        return false;
    }
    let bare = matches!(&table.data, NodeData::Element { attrs, .. } if attrs.borrow().is_empty());
    border || th || bare
}

fn align_of(v: &str) -> Option<Align> {
    match v.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Some(Align::Left),
        "center" => Some(Align::Center),
        "right" | "end" => Some(Align::Right),
        "justify" => Some(Align::Justify),
        _ => None,
    }
}

pub fn from_html(html: &str) -> Doc {
    from_html_with(html, &HashMap::new())
}

/// the text of a link is kept up to here, a site name in it is much shorter
const MAX_LINK_TEXT: usize = 300;

/// The address and the text of every link, in the order they come. No depth limit: a link
/// deep in the page is one that can be clicked too. A link in a link can be done with a
/// table or svg: the outer one has all the text in it, like it is seen. Every node is
/// looked at once however deep they go, a link is a piece of the one text.
pub fn link_texts(html: &str) -> Vec<(String, String)> {
    enum Step {
        Node(Handle),
        End(usize),
    }
    let Ok(dom) = parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut html.as_bytes())
    else {
        return Vec::new();
    };
    // all text of the page, spaces as one
    let mut all = String::new();
    let mut links: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    let mut todo = vec![Step::Node(dom.document.clone())];
    while let Some(step) = todo.pop() {
        let node = match step {
            Step::End(i) => {
                links[i].1.end = all.len();
                continue;
            }
            Step::Node(n) => n,
        };
        match &node.data {
            // code and css is no text that somebody sees
            NodeData::Element { name, .. } if matches!(&*name.local, "script" | "style" | "title") => continue,
            NodeData::Element { name, .. } if &*name.local == "a" => {
                if let Some(href) = attr(&node, "href") {
                    todo.push(Step::End(links.len()));
                    links.push((href, all.len()..all.len()));
                }
            }
            NodeData::Text { contents } => {
                for c in contents.borrow().chars() {
                    if !c.is_whitespace() {
                        all.push(c);
                    } else if !all.ends_with(' ') {
                        all.push(' ');
                    }
                }
            }
            _ => {}
        }
        todo.extend(node.children.borrow().iter().rev().map(|c| Step::Node(c.clone())));
    }
    links
        .into_iter()
        .map(|(href, r)| {
            let text = all.get(r).unwrap_or_default().trim_start();
            (href, text.chars().take(MAX_LINK_TEXT).collect::<String>().trim_end().to_owned())
        })
        .collect()
}

/// The https pictures of a mail, each once and in the order they come, at most `max`.
/// Tracking pixels (1 by 1) are left out. The addresses are as the page means them
/// (`&amp;` is `&`), the same keys `from_html_with` looks up.
pub fn web_pictures(html: &str, max: usize) -> Vec<String> {
    fn walk(node: &Handle, out: &mut Vec<String>, max: usize, depth: usize) {
        if depth > MAX_DEPTH || out.len() >= max {
            return;
        }
        if let NodeData::Element { name, .. } = &node.data {
            let tag = name.local.to_string().to_ascii_lowercase();
            if SKIP.contains(&tag.as_str()) {
                return;
            }
            if tag == "img" {
                if let Some(u) = attr(node, "src").as_deref().and_then(https_src)
                    && !is_pixel(node)
                    && !out.iter().any(|x| x == u)
                {
                    out.push(u.to_owned());
                }
                return;
            }
        }
        for c in node.children.borrow().iter() {
            walk(c, out, max, depth + 1);
        }
    }
    let Ok(dom) = parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut html.as_bytes())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk(&dom.document, &mut out, max, 0);
    out
}

/// Like `from_html`, and a web picture whose address is in `web` becomes a picture
/// with that content id (the bytes come later, the caller fetches them).
pub fn from_html_with(html: &str, web: &HashMap<String, String>) -> Doc {
    let dom = parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut html.as_bytes());
    let Ok(dom) = dom else {
        return Doc::from_text(html);
    };
    let mut b = Builder {
        blocks: Vec::new(),
        cur: Block::default(),
        lists: Vec::new(),
        web: web.clone(),
        next_table: 0,
    };
    b.walk(&dom.document, &Style::default(), Ctx::default(), 0);
    b.flush(Ctx::default(), false);
    let mut doc = Doc { blocks: b.blocks };
    if doc.blocks.is_empty() {
        return Doc::new();
    }
    for block in &mut doc.blocks {
        // the same cleanup the model does after every edit
        let runs = std::mem::take(&mut block.runs);
        let mut out: Vec<Run> = Vec::new();
        for r in runs.into_iter().filter(|r| !r.text.is_empty()) {
            match out.last_mut() {
                Some(l) if l.style == r.style && r.style.image.is_none() => {
                    l.text.push_str(&r.text)
                }
                _ => out.push(r),
            }
        }
        block.runs = out;
    }
    doc.fix_tables();
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pos, to_html};

    #[test]
    fn very_deep_text_loses_its_layout_and_not_its_words() {
        let n = MAX_DEPTH + 20;
        let html = format!("<p>top</p>{}<p>one</p><b>t</b>wo<script>no()</script>{}", "<div>".repeat(n), "</div>".repeat(n));
        let text: Vec<String> = from_html(&html).blocks.iter().map(|b| b.text()).collect();
        let text = text.join(" ");
        assert!(text.starts_with("top") && text.contains("one") && text.contains("two"), "{text}");
        assert!(!text.contains("no()"));
    }

    #[test]
    fn outlook_like_html_comes_in() {
        let d = from_html(
            "<html><head><style>p{}</style></head><body><h1>Title</h1>\
             <div style='text-align:center'>Hi <b>you</b> <span style='color:#ff0000;font-size:16pt'>red</span></div>\
             <div><br></div><ul><li>one</li><li>two<ol><li>sub</li></ol></li></ul>\
             <p style='margin-left:40px'>moved</p><script>bad()</script>\
             <font color=blue face=Georgia size=5>old</font> <a href='https://x.com'>link</a>\
             <a href='javascript:x'>bad</a> <img src='cid:pic1'><img src='https://t/p.gif'></body></html>",
        );
        let kinds: Vec<Kind> = d.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(kinds[0], Kind::Heading(1));
        assert_eq!(d.blocks[1].align, Align::Center);
        assert_eq!(d.blocks[1].text(), "Hi you red");
        assert!(d.blocks[1].runs[1].style.bold);
        assert_eq!(d.blocks[1].runs[3].style.color, Some(0xff0000));
        assert_eq!(d.blocks[1].runs[3].style.size, Some(16));
        assert!(d.blocks[2].is_empty());
        assert_eq!(
            (d.blocks[3].kind, d.blocks[4].kind),
            (Kind::Bullet, Kind::Bullet)
        );
        assert_eq!((d.blocks[5].kind, d.blocks[5].indent), (Kind::Numbered, 1));
        assert_eq!(
            (d.blocks[6].text().as_str(), d.blocks[6].indent),
            ("moved", 1)
        );
        let last = d.blocks.last().unwrap();
        assert!(!d.flat_text().contains("bad()"));
        assert!(
            last.runs
                .iter()
                .any(|r| r.style.color == Some(0x0000ff) && r.style.size == Some(18))
        );
        assert!(
            last.runs
                .iter()
                .any(|r| r.style.link.as_deref() == Some("https://x.com"))
        );
        assert!(
            last.runs
                .iter()
                .all(|r| r.style.link.as_deref() != Some("javascript:x"))
        );
        assert_eq!(
            last.runs.iter().filter(|r| r.style.image.is_some()).count(),
            1
        );
    }

    #[test]
    fn round_trip_keeps_the_look() {
        let mut d = Doc::from_text("Head\nbody text\nitem");
        d.blocks[0].kind = Kind::Heading(2);
        d.blocks[2].kind = Kind::Numbered;
        d.blocks[1].indent = 2;
        d.format(Pos::new(1, 0), Pos::new(1, 4), |s| {
            s.italic = true;
            s.highlight = Some(0xffff00);
            s.font = Some("Georgia".into());
        });
        let back = from_html(&to_html(&d));
        assert_eq!(back.flat_text(), d.flat_text());
        assert_eq!(back.blocks[0].kind, Kind::Heading(2));
        assert_eq!(back.blocks[1].indent, 2);
        assert_eq!(back.blocks[2].kind, Kind::Numbered);
        let s = &back.blocks[1].runs[0].style;
        assert!(s.italic && s.highlight == Some(0xffff00) && s.font.as_deref() == Some("Georgia"));
    }

    #[test]
    fn colors_and_sizes() {
        assert_eq!(parse_color("#f00"), Some(0xff0000));
        assert_eq!(parse_color("rgb(0, 128, 255)"), Some(0x0080ff));
        assert_eq!(parse_color("nope"), None);
        assert_eq!(parse_size("16px"), Some(12));
        assert_eq!(parse_size("11pt"), Some(11));
        assert_eq!(parse_size("1000pt"), Some(96));
        assert_eq!(parse_size("big"), None);
    }

    #[test]
    fn a_dark_newsletter_gives_no_black_bars() {
        let d = from_html(
            r##"<body style="background-color:#000"><table><tr><td bgcolor="#111" style="background:#111">
            <p style="color:#ffffff">Forge your own adventure</p>
            <span style="background-color:#ff9900;color:#000">QUEST</span></td></tr></table></body>"##,
        );
        let runs: Vec<_> = d.blocks.iter().flat_map(|b| b.runs.iter()).collect();
        let forge = runs.iter().find(|r| r.text.contains("Forge")).unwrap();
        // no bar from the body or cell, and white text gets the normal colour
        assert_eq!(forge.style.highlight, None);
        assert_eq!(forge.style.color, None);
        // a marker on a span stays
        let quest = runs.iter().find(|r| r.text.contains("QUEST")).unwrap();
        assert_eq!(quest.style.highlight, Some(0xff9900));
    }

    #[test]
    fn link_text_is_what_is_seen() {
        let l = link_texts("<a href='https://a.b'>one <style>x.com{}</style>two</a>");
        assert_eq!(l, [("https://a.b".to_owned(), "one two".to_owned())]);
    }

    #[test]
    fn links_with_their_text() {
        let l = link_texts("<p><a href='https://a&#46;b/?x=1&amp;y'> one <b>two</b></a><a name=x>no</a><a href=c></a>");
        assert_eq!(l, [("https://a.b/?x=1&y".into(), "one two".into()), ("c".to_string(), String::new())]);
    }

    #[test]
    fn links_in_links_are_read_once_and_whole() {
        let html = format!("<svg>{}x{}</svg><a href=z>last</a>", "<a href=q>t".repeat(3000), "</a>".repeat(3000));
        let l = link_texts(&html);
        assert_eq!(l.len(), 3001);
        assert!(l.iter().all(|(_, t)| t.len() <= MAX_LINK_TEXT));
        assert_eq!(l[3000], ("z".to_owned(), "last".to_owned()));
        // a link inside does not hide the text of the one around it
        for inner in ["", "#", "https://evil.example"] {
            let html = format!("<a href=https://evil.example><table><tr><td>bank.<a href='{inner}'>example</a></td></tr></table></a>");
            let l = link_texts(&html);
            assert!(l.contains(&("https://evil.example".into(), "bank.example".into())), "{l:?}");
        }
    }

    #[test]
    fn a_picture_address_with_other_letters_is_no_crash() {
        for src in ["1234567é.png", "https:/é/x.png", "日本語日本語"] {
            let html = format!("<p>a<img src=\"{src}\">b</p>");
            assert!(web_pictures(&html, 10).is_empty(), "{src}");
            from_html(&html);
        }
    }

    #[test]
    fn web_pictures_https_only_once_and_no_pixels() {
        let html = "<p><img src='https://a.example/x.png?a=1&amp;b=2'>\
                    <img src='http://b.example/y.gif'><img src='cid:c1'>\
                    <img src='https://t.example/open.gif' width='1' height='1'>\
                    <img src='data:image/png;base64,AAA'><img data-src='https://n.example/z.png'>\
                    <img src='https://a.example/x.png?a=1&amp;b=2'><img src=' HTTPS://c.example/z.jpg '></p>\
                    <script>var i='<img src=\"https://s.example/s.png\">'</script>";
        assert_eq!(
            web_pictures(html, 10),
            vec!["https://a.example/x.png?a=1&b=2", "HTTPS://c.example/z.jpg"]
        );
        // the limit on the number
        assert_eq!(web_pictures(html, 1).len(), 1);
        assert!(web_pictures("<p>no pictures</p>", 10).is_empty());
    }

    #[test]
    fn a_web_picture_with_an_id_comes_in_the_others_stay_out() {
        let html = "<div>Hi<img src='https://a.example/x.png?a=1&amp;b=2'>\
                    <img src='https://other.example/y.png'><img src='cid:c1'></div>";
        let web = HashMap::from([(
            "https://a.example/x.png?a=1&b=2".to_owned(),
            "web1.abc@kopermail".to_owned(),
        )]);
        let ids: Vec<String> = from_html_with(html, &web)
            .blocks
            .iter()
            .flat_map(|b| b.runs.iter())
            .filter_map(|r| r.style.image.clone())
            .collect();
        assert_eq!(ids, vec!["web1.abc@kopermail", "c1"]);
        // without ids it is as before: only the cid one
        let plain: Vec<String> = from_html(html)
            .blocks
            .iter()
            .flat_map(|b| b.runs.iter())
            .filter_map(|r| r.style.image.clone())
            .collect();
        assert_eq!(plain, vec!["c1"]);
        // and the html out has the content id, so the sent mail finds its file
        let out = crate::to_html(&from_html_with(html, &web));
        assert!(out.contains("cid:web1.abc@kopermail"));
        assert!(!out.contains("other.example"));
    }

    fn cells(d: &Doc) -> Vec<(u16, u16, String)> {
        d.blocks
            .iter()
            .filter_map(|b| b.cell.map(|c| (c.row, c.col, b.text())))
            .collect()
    }

    #[test]
    fn a_table_goes_out_and_comes_back_as_a_table() {
        let mut d = Doc::from_text("Prices");
        let p = d.insert_table(d.end(), 2, 2).unwrap();
        for (i, t) in ["Item", "Cost", "Tea <b>", "3 & 4"].iter().enumerate() {
            d.insert(Pos::new(p.block + i, 0), t, &Style::default());
        }
        let h = to_html(&d);
        assert!(h.contains("<table style=\"border-collapse:collapse;width:100%\"><tr><td style=\"border:1px solid #c8c8c8;padding:4px 8px;vertical-align:top\"><div>Item</div></td>"), "{h}");
        assert!(h.contains("Tea &lt;b&gt;") && h.contains("3 &amp; 4"), "{h}");
        let back = from_html(&h);
        assert_eq!(
            cells(&back),
            vec![
                (0, 0, "Item".into()),
                (0, 1, "Cost".into()),
                (1, 0, "Tea <b>".into()),
                (1, 1, "3 & 4".into())
            ]
        );
        assert_eq!(back.blocks[0].text(), "Prices");
        assert!(back.blocks.last().unwrap().cell.is_none());
        // a draft opens again as it was
        assert_eq!(to_html(&back), h);
    }

    #[test]
    fn data_tables_come_in_layout_tables_stay_text() {
        // bare, as the layout helper writes it, with th, colspan and a short row
        let d = from_html(
            "<table><thead><tr><th>Name</th><th>Qty</th><th>Note</th></tr></thead>\
             <tbody><tr><td colspan=2>wide</td><td>x</td></tr><tr><td>short</td></tr></tbody></table>",
        );
        let c = cells(&d);
        assert_eq!(c.len(), 9);
        assert_eq!(c[0], (0, 0, "Name".into()));
        assert!(d.blocks[0].runs[0].style.bold);
        assert_eq!(c[3], (1, 0, "wide".into()));
        assert_eq!(c[4], (1, 1, String::new()));
        assert_eq!(c[5], (1, 2, "x".into()));
        assert_eq!(c[6], (2, 0, "short".into()));
        // a newsletter: border 0, nested tables, one big cell. Text as before
        let news = from_html(
            "<table width=600 border=0 cellpadding=0><tr><td>\
             <table border=1><tr><td>a</td><td>b</td></tr></table></td></tr></table>\
             <table role=presentation border=1><tr><td>c</td><td>d</td></tr></table>\
             <table border=1><tr><td>only one</td></tr></table>\
             <table border=0 width=100%><tr><td>e</td><td>f</td></tr></table>",
        );
        assert!(news.blocks.iter().all(|b| b.cell.is_none()));
        let text = news.flat_text();
        for w in ["a", "b", "c", "d", "only one", "e", "f"] {
            assert!(text.contains(w), "{text}");
        }
    }

    #[test]
    fn hostile_tables_stay_small() {
        // more columns or rows than allowed: text, no grid
        let wide = format!("<table border=1><tr>{}</tr></table>", "<td>x</td>".repeat(50));
        assert!(from_html(&wide).blocks.iter().all(|b| b.cell.is_none()));
        let long = format!("<table border=1>{}</table>", "<tr><td>a</td><td>b</td></tr>".repeat(300));
        assert!(from_html(&long).blocks.iter().all(|b| b.cell.is_none()));
        // a giant colspan is capped, deep nesting does not blow up
        let d = from_html("<table border=1><tr><td colspan=99999>a</td></tr><tr><td>c</td><td>d</td></tr></table>");
        let (rows, cols) = d.table_size(0).unwrap();
        assert!(rows == 2 && cols <= MAX_COLS);
        let deep = format!("<table border=1><tr><td>{}x{}</td><td>y</td></tr></table>", "<div>".repeat(5000), "</div>".repeat(5000));
        let _ = from_html(&deep);
        // scripts in a cell stay out
        let s = from_html("<table border=1><tr><td><script>bad()</script>ok</td><td>2</td></tr></table>");
        assert!(!s.flat_text().contains("bad"));
    }

    #[test]
    fn sup_text_stays_plain_text() {
        // the editor has no superscript: the digits stay as they are, no "^" in the quote
        assert_eq!(from_html("<p>Only 17<sup>99</sup> today</p>").flat_text(), "Only 1799 today");
        assert_eq!(from_html("<p>17<sup>e</sup> eeuw</p>").flat_text(), "17e eeuw");
    }
}
