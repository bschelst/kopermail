// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Line layout of the document: every block wraps on its own, pieces of one style are
//! shaped by gpui, different fonts and sizes can sit on one line with a shared baseline.
//! The same layout answers where the caret is and which position a click hits.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    Font, FontStyle, FontWeight, Hsla, Image, Pixels, Point, ShapedLine, SharedString,
    StrikethroughStyle, TextRun, UnderlineStyle, Window, px, rgb,
};
use richtext::{Align, Block, Doc, ImageFx, Kind, Pos, Style};

use super::picfx;

pub const PAD: f32 = 14.;
pub const INDENT: f32 = 40.;
const LIST_GUTTER: f32 = 26.;
const QUOTE_GUTTER: f32 = 14.;
/// line spacing like "single" in outlook
const LINE_FACTOR: f32 = 1.2;
pub const DEFAULT_PT: u16 = 11;

/// A picture known to the editor: the pixels and its natural size.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<Image>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct Piece {
    /// byte range in the block text
    pub range: Range<usize>,
    pub x: Pixels,
    pub width: Pixels,
    pub ascent: Pixels,
    pub descent: Pixels,
    /// shared: a line copied out of the memo is cheap (a shaped line is big)
    pub shaped: Option<std::rc::Rc<ShapedLine>>,
    pub picture: Option<Picture>,
    /// a picture run: its id, format and the size of the picture inside the box
    pub image: Option<PieceImage>,
}

#[derive(Clone)]
pub struct PieceImage {
    pub cid: String,
    pub fx: Option<ImageFx>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct LineBox {
    pub block: usize,
    pub start: usize,
    pub end: usize,
    /// top of the line, from the top of the editor
    pub y: Pixels,
    pub height: Pixels,
    /// baseline from `y`
    pub baseline: Pixels,
    /// where text starts when the line is empty
    pub x0: Pixels,
    pub pieces: Vec<Piece>,
    /// the line continues in the next line box (wrapped)
    pub wrapped: bool,
    /// in a table: index in `Layout::tables` and the cell (row * cols + col)
    pub cell: Option<(usize, usize)>,
}

/// Where a table sits: the grid lines and which lines are in which cell.
pub struct TableBox {
    /// x of the column borders, one more than columns
    pub xs: Vec<Pixels>,
    /// y of the row borders, one more than rows
    pub ys: Vec<Pixels>,
    pub cols: usize,
    /// per cell (row major) the range of `Layout::lines`
    pub cells: Vec<Range<usize>>,
    /// clicks between these y belong to the table (the gap around it too)
    pub top: Pixels,
    pub bottom: Pixels,
}

pub struct Marker {
    pub shaped: ShapedLine,
    pub x: Pixels,
    pub baseline_y: Pixels,
    pub ascent: Pixels,
}

#[derive(Default)]
pub struct Layout {
    pub lines: Vec<LineBox>,
    pub markers: Vec<Marker>,
    /// x and y range of the quote bars
    pub bars: Vec<(Pixels, Pixels, Pixels)>,
    pub tables: Vec<TableBox>,
    pub height: Pixels,
}

/// cell padding and the room above and under a table
const CELL_PAD_X: f32 = 6.;
const CELL_PAD_Y: f32 = 3.;
const TABLE_GAP: f32 = 6.;

pub fn pt_to_px(pt: f32) -> Pixels {
    px(pt * 4. / 3.)
}

fn hsla(c: u32) -> Hsla {
    rgb(c).into()
}

/// Text colour on the page. On the dark page a dark colour gets lighter so it stays
/// readable, the mail itself keeps the real colour.
pub fn ink(c: u32, dark: bool) -> u32 {
    if !dark {
        return c;
    }
    let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    let luma = (299 * r + 587 * g + 114 * b) / 1000;
    match c {
        0x0563c1 => 0x6cb6ff,
        0x0f4761 => 0x8cc8e8,
        _ if r.max(g).max(b) < 48 => 0xe6e6e6,
        // mix with white so a dark blue or red is still that colour, but readable
        _ if luma < 130 => {
            let up = |v: u32| v + (255 - v) / 2;
            (up(r) << 16) | (up(g) << 8) | up(b)
        }
        _ => c,
    }
}

/// The style of a bullet or number: the one of the first letter, so it has the same
/// size, color and boldness, but no underline, strike or highlight (like word does it).
/// Else the dot of a underlined line was underlined too.
fn marker_style(text: Style) -> Style {
    Style {
        underline: false,
        strike: false,
        highlight: None,
        // a line that starts with a link: the dot is no link, so no link line either
        link: None,
        ..text
    }
}

/// A highlight bright enough that light text on it is hard to read (yellow, green...).
pub fn light_marker(c: u32) -> bool {
    let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    (299 * r + 587 * g + 114 * b) / 1000 >= 140
}

/// The first font of a css list that the system has, else the ui font.
pub struct Fonts {
    known: HashMap<String, bool>,
    fallback: SharedString,
    /// css lists asked before, every word asks it again on a layout
    resolved: std::cell::RefCell<HashMap<String, SharedString>>,
    /// dark page: default black text becomes light, only on screen
    pub dark: bool,
    /// {{KM_...}} variables get a coloured token look (the template editor)
    pub vars: bool,
}

impl Fonts {
    pub fn new(window: &Window) -> Self {
        let names = window.text_system().all_font_names();
        let mut known = HashMap::new();
        for n in names {
            known.insert(n.to_ascii_lowercase(), true);
        }
        Self {
            known,
            fallback: window.text_style().font_family.clone(),
            resolved: std::cell::RefCell::new(HashMap::new()),
            dark: false,
            vars: false,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.known.contains_key(&name.to_ascii_lowercase())
    }

    /// "Aptos,Calibri,sans-serif" to a family the system can draw, remembered.
    pub fn resolve(&self, list: Option<&str>) -> SharedString {
        // no list and an empty one both end on the default
        let key = list.unwrap_or("");
        if let Some(f) = self.resolved.borrow().get(key) {
            return f.clone();
        }
        let f = self.resolve_new(list);
        let mut memo = self.resolved.borrow_mut();
        // a mail with odd font names can not grow it without end
        if memo.len() > 256 {
            memo.clear();
        }
        memo.insert(key.to_owned(), f.clone());
        f
    }

    fn resolve_new(&self, list: Option<&str>) -> SharedString {
        // outlook's default first, then look-alikes that linux usually has
        const DEFAULT: [&str; 7] = [
            "Aptos",
            "Calibri",
            "Carlito",
            "Segoe UI",
            "Noto Sans",
            "Liberation Sans",
            "DejaVu Sans",
        ];
        const SERIF: [&str; 4] = [
            "Times New Roman",
            "Liberation Serif",
            "Noto Serif",
            "DejaVu Serif",
        ];
        const MONO: [&str; 4] = [
            "Courier New",
            "Liberation Mono",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
        ];
        let wanted: Vec<String> = list
            .unwrap_or("")
            .split(',')
            .map(|f| f.trim().trim_matches(['\'', '"']).to_owned())
            .filter(|f| !f.is_empty())
            .collect();
        for w in &wanted {
            let generic: &[&str] = match w.to_ascii_lowercase().as_str() {
                "serif" => &SERIF,
                "monospace" => &MONO,
                "sans-serif" => &DEFAULT,
                _ => &[],
            };
            if self.has(w) {
                return w.clone().into();
            }
            if let Some(g) = generic.iter().find(|g| self.has(g)) {
                return (*g).into();
            }
        }
        DEFAULT
            .iter()
            .find(|f| self.has(f))
            .map(|f| SharedString::from(*f))
            .unwrap_or_else(|| self.fallback.clone())
    }
}

fn block_pt(kind: Kind) -> f32 {
    match kind {
        Kind::Heading(1) => 20.,
        Kind::Heading(2) => 16.,
        Kind::Heading(_) => 14.,
        _ => f32::from(DEFAULT_PT),
    }
}

/// Space above a block, headings get some air like in outlook.
fn space_before(kind: Kind) -> f32 {
    match kind {
        Kind::Heading(_) => 10.,
        _ => 0.,
    }
}

fn text_run(style: &Style, kind: Kind, len: usize, fonts: &Fonts) -> (TextRun, Pixels) {
    let heading = matches!(kind, Kind::Heading(_));
    let size = style.size.map_or(block_pt(kind), f32::from);
    let mut font: Font = gpui::font(fonts.resolve(style.font.as_deref()));
    if style.bold || heading {
        font.weight = FontWeight::BOLD;
    }
    if style.italic {
        font.style = FontStyle::Italic;
    }
    let link = style.link.is_some();
    let color = hsla(ink(
        match style.color {
            Some(c) => c,
            None if link => 0x0563c1,
            None if heading => 0x0f4761,
            None => 0x000000,
        },
        // on a light highlight the dark page keeps the real dark text, white on yellow
        // was not readable
        fonts.dark && !style.highlight.is_some_and(light_marker),
    ));
    let underline = (style.underline || link).then(|| UnderlineStyle {
        thickness: px(1.),
        color: Some(color),
        wavy: false,
    });
    let run = TextRun {
        len,
        font,
        color,
        background_color: style.highlight.map(hsla),
        underline,
        strikethrough: style.strike.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: Some(color),
        }),
    };
    (run, pt_to_px(size))
}

/// the colours of a variable token: light accent behind, accent text
const VAR_BG: u32 = 0xdbe7fb;
const VAR_INK: u32 = 0x1a56c4;

/// The runs of one chunk: a variable at its start gets the token look.
fn chunk_runs(style: &Style, kind: Kind, text: &str, fonts: &Fonts) -> (Vec<TextRun>, Pixels) {
    let n = if fonts.vars {
        crate::tvars::var_len(text)
    } else {
        0
    };
    if n == 0 || n > text.len() || !text.is_char_boundary(n) {
        let (tr, size) = text_run(style, kind, text.len(), fonts);
        return (vec![tr], size);
    }
    let token = Style {
        color: Some(VAR_INK),
        highlight: Some(VAR_BG),
        ..style.clone()
    };
    let (a, size) = text_run(&token, kind, n, fonts);
    let mut runs = vec![a];
    if n < text.len() {
        runs.push(text_run(style, kind, text.len() - n, fonts).0);
    }
    (runs, size)
}

/// Text cut where a line may break: after spaces.
fn chunks(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev_space = false;
    for (i, c) in text.char_indices() {
        let space = c.is_whitespace();
        if prev_space && !space && i > start {
            out.push(start..i);
            start = i;
        }
        prev_space = space;
    }
    if start < text.len() {
        out.push(start..text.len());
    }
    out
}

struct LineBuilder {
    pieces: Vec<Piece>,
    x: Pixels,
    start: usize,
}

/// What every block of the layout needs.
struct Lc<'a> {
    doc: &'a Doc,
    pictures: &'a HashMap<String, Picture>,
    fonts: &'a Fonts,
    ts: Arc<gpui::WindowTextSystem>,
    memo: std::cell::RefCell<&'a mut super::memo::BlockMemo>,
    shapes: std::cell::RefCell<&'a mut super::memo::ShapeCache>,
}

pub fn layout(
    doc: &Doc,
    width: Pixels,
    pictures: &HashMap<String, Picture>,
    fonts: &Fonts,
    memo: &mut super::memo::BlockMemo,
    shapes: &mut super::memo::ShapeCache,
    window: &mut Window,
) -> Layout {
    let mut out = Layout::default();
    let mut y = px(PAD);
    memo.begin(fonts.dark, fonts.vars);
    shapes.begin(fonts.dark, fonts.vars);
    let lc = Lc {
        doc,
        pictures,
        fonts,
        ts: window.text_system().clone(),
        memo: std::cell::RefCell::new(memo),
        shapes: std::cell::RefCell::new(shapes),
    };
    let mut bi = 0;
    while bi < doc.blocks.len() {
        if let Some((_, end)) = doc.table_span(bi) {
            let end = end.max(bi + 1);
            y = layout_table(&mut out, &lc, bi, end, px(PAD), width - px(PAD), y);
            bi = end;
            continue;
        }
        y += px(space_before(doc.blocks[bi].kind));
        y = place_block(&mut out, &lc, bi, px(PAD), width - px(PAD), y, None);
        bi += 1;
    }
    out.height = y + px(PAD);
    lc.memo.into_inner().end();
    lc.shapes.into_inner().end();
    out
}

/// One block between `left` and `right` from `y` down, returns the y under it.
fn place_block(
    out: &mut Layout,
    lc: &Lc,
    bi: usize,
    left: Pixels,
    right: Pixels,
    mut y: Pixels,
    cell: Option<(usize, usize)>,
) -> Pixels {
    let doc = lc.doc;
    let block = &doc.blocks[bi];
    let indent = px(INDENT * f32::from(block.indent));
    let gutter = match block.kind {
        Kind::Bullet | Kind::Numbered => px(LIST_GUTTER),
        Kind::Quote => px(QUOTE_GUTTER),
        _ => px(0.),
    };
    let x0 = left + indent + gutter;
    // a narrow table cell still gets a bit of room, it just runs over
    let right = right.max(x0 + px(if cell.is_some() { 20. } else { 40. }));
    let avail = right - x0;
    let block_top = y;
    let wrap = || wrap_block(block, bi, x0, avail, lc);
    // a picture hangs on the pictures that are loaded, those blocks are made every time
    let lines = if block.runs.iter().any(|r| r.style.image.is_some()) {
        wrap()
    } else {
        lc.memo.borrow_mut().lines(block, bi, x0, avail, wrap)
    };
    let first_line = out.lines.len();
    for mut line in lines {
        line.y = y;
        line.cell = cell;
        y += line.height;
        align(&mut line, block.align, x0, avail);
        out.lines.push(line);
    }
    // list marker on the first line, quote bar along the block
    if matches!(block.kind, Kind::Bullet | Kind::Numbered)
        && let Some(first) = out.lines.get(first_line)
    {
        let label: SharedString = if block.kind == Kind::Bullet {
            if block.indent.is_multiple_of(2) {
                "•".into()
            } else {
                "◦".into()
            }
        } else {
            format!("{}.", doc.number_of(bi)).into()
        };
        let (run, size) = text_run(
            &marker_style(block.style_at(0)),
            Kind::Paragraph,
            label.len(),
            lc.fonts,
        );
        let shaped = lc.ts.shape_line(label, size, &[run], None);
        let ascent = shaped.ascent;
        out.markers.push(Marker {
            x: x0 - gutter + px(4.),
            baseline_y: first.y + first.baseline,
            ascent,
            shaped,
        });
    }
    if block.kind == Kind::Quote {
        out.bars.push((x0 - gutter + px(2.), block_top, y));
    }
    y
}

/// The table in blocks `s..e`: even columns over the width, a row as high as its
/// highest cell. Returns the y under it.
fn layout_table(
    out: &mut Layout,
    lc: &Lc,
    s: usize,
    e: usize,
    left: Pixels,
    right: Pixels,
    top: Pixels,
) -> Pixels {
    let blocks = &lc.doc.blocks;
    let (mut rows, mut cols) = (1usize, 1usize);
    for c in blocks[s..e].iter().filter_map(|b| b.cell) {
        rows = rows.max(usize::from(c.row) + 1);
        cols = cols.max(usize::from(c.col) + 1);
    }
    let rows = rows.min(richtext::MAX_ROWS);
    let cols = cols.min(richtext::MAX_COLS);
    let width = (right - left).max(px(40.));
    let col_w = width / cols as f32;
    let xs: Vec<Pixels> = (0..=cols).map(|i| left + col_w * i as f32).collect();
    let ti = out.tables.len();
    let mut cells = vec![0..0; rows * cols];
    let start = top + px(TABLE_GAP);
    let mut ys = vec![start];
    let (mut row_top, mut row_bottom) = (start, start);
    let mut cur_row = None;
    let mut i = s;
    while i < e {
        let c = blocks[i].cell.unwrap_or_default();
        let r = usize::from(c.row).min(rows - 1);
        let col = usize::from(c.col).min(cols - 1);
        if cur_row != Some(r) {
            if cur_row.is_some() {
                ys.push(row_bottom);
                row_top = row_bottom;
            }
            cur_row = Some(r);
        }
        let mut j = i + 1;
        while j < e && blocks[j].cell == blocks[i].cell {
            j += 1;
        }
        let idx = r * cols + col;
        let first_line = out.lines.len();
        let mut cy = row_top + px(CELL_PAD_Y);
        let (cl, cr) = (xs[col] + px(CELL_PAD_X), xs[col + 1] - px(CELL_PAD_X));
        for (k, b) in blocks.iter().enumerate().take(j).skip(i) {
            cy += px(space_before(b.kind));
            cy = place_block(out, lc, k, cl, cr, cy, Some((ti, idx)));
        }
        row_bottom = row_bottom.max(cy + px(CELL_PAD_Y));
        if let Some(slot) = cells.get_mut(idx) {
            if slot.start == slot.end {
                *slot = first_line..out.lines.len();
            } else {
                slot.end = out.lines.len();
            }
        }
        i = j;
    }
    ys.push(row_bottom);
    out.tables.push(TableBox {
        xs,
        ys,
        cols,
        cells,
        top,
        bottom: row_bottom + px(TABLE_GAP),
    });
    row_bottom + px(TABLE_GAP)
}

#[allow(clippy::too_many_arguments)]
fn wrap_block(block: &Block, bi: usize, x0: Pixels, avail: Pixels, lc: &Lc) -> Vec<LineBox> {
    let (pictures, fonts, ts) = (lc.pictures, lc.fonts, &lc.ts);
    let mut lines = Vec::new();
    let mut cur = LineBuilder {
        pieces: Vec::new(),
        x: px(0.),
        start: 0,
    };
    let finish = |cur: &mut LineBuilder, end: usize, wrapped: bool, lines: &mut Vec<LineBox>| {
        let pieces = std::mem::take(&mut cur.pieces);
        lines.push(make_line(
            bi, cur.start, end, x0, pieces, wrapped, block, fonts, ts,
        ));
        cur.x = px(0.);
        cur.start = end;
    };
    let mut at = 0;
    for run in &block.runs {
        let run_start = at;
        at += run.text.len();
        if let Some(cid) = &run.style.image {
            let pic = pictures.get(cid).cloned();
            let fx = run.style.image_fx;
            let (iw, ih) = pic.as_ref().map_or((80., 60.), |p| {
                picfx::image_size(p.width, p.height, fx.as_ref(), f32::from(avail))
            });
            // border, frame and shadow make the box bigger than the picture
            let (w, h) = picfx::box_size(iw, ih, fx.as_ref());
            if cur.x + px(w) > avail && !cur.pieces.is_empty() {
                finish(&mut cur, run_start, true, &mut lines);
            }
            cur.pieces.push(Piece {
                range: run_start..at,
                x: cur.x,
                width: px(w),
                ascent: px(h),
                descent: px(0.),
                shaped: None,
                picture: pic,
                image: Some(PieceImage {
                    cid: cid.clone(),
                    fx,
                    width: iw,
                    height: ih,
                }),
            });
            cur.x += px(w);
            continue;
        }
        for chunk in chunks(&run.text) {
            let mut piece_start = run_start + chunk.start;
            let mut text = &run.text[chunk.clone()];
            loop {
                // a word is shaped once, the layouts at the other widths share it
                let shaped = lc
                    .shapes
                    .borrow_mut()
                    .get(text, &run.style, block.kind, || {
                        let (runs, size) = chunk_runs(&run.style, block.kind, text, fonts);
                        ts.shape_line(SharedString::from(text.to_owned()), size, &runs, None)
                    });
                let w = shaped.width;
                let fits = cur.x + w <= avail;
                // trailing spaces may hang over the edge
                let fits_trimmed = cur.x + shaped.x_for_index(text.trim_end().len()) <= avail;
                if fits || fits_trimmed || (cur.pieces.is_empty() && w <= avail) {
                    cur.pieces.push(Piece {
                        range: piece_start..piece_start + text.len(),
                        x: cur.x,
                        width: w,
                        ascent: shaped.ascent,
                        descent: shaped.descent,
                        shaped: Some(shaped),
                        picture: None,
                        image: None,
                    });
                    cur.x += w;
                    break;
                }
                if !cur.pieces.is_empty() {
                    finish(&mut cur, piece_start, true, &mut lines);
                    continue;
                }
                // one word longer than the line: cut it where it stops fitting
                let mut cut = shaped.index_for_x(avail).unwrap_or(0);
                while cut > 0 && !text.is_char_boundary(cut) {
                    cut -= 1;
                }
                if cut == 0 {
                    cut = text.chars().next().map_or(text.len(), char::len_utf8);
                }
                let head = &text[..cut];
                let (tr, size) = text_run(&run.style, block.kind, head.len(), fonts);
                let hs = ts.shape_line(SharedString::from(head.to_owned()), size, &[tr], None);
                cur.pieces.push(Piece {
                    range: piece_start..piece_start + cut,
                    x: cur.x,
                    width: hs.width,
                    ascent: hs.ascent,
                    descent: hs.descent,
                    shaped: Some(std::rc::Rc::new(hs)),
                    picture: None,
                    image: None,
                });
                piece_start += cut;
                text = &text[cut..];
                finish(&mut cur, piece_start, true, &mut lines);
                if text.is_empty() {
                    break;
                }
            }
        }
    }
    finish(&mut cur, block.len(), false, &mut lines);
    lines
}

#[allow(clippy::too_many_arguments)]
fn make_line(
    bi: usize,
    start: usize,
    end: usize,
    x0: Pixels,
    pieces: Vec<Piece>,
    wrapped: bool,
    block: &Block,
    fonts: &Fonts,
    ts: &Arc<gpui::WindowTextSystem>,
) -> LineBox {
    let (mut ascent, mut descent) = (px(0.), px(0.));
    for p in &pieces {
        ascent = ascent.max(p.ascent);
        descent = descent.max(p.descent);
    }
    if pieces.iter().all(|p| p.shaped.is_none()) {
        // empty line or only pictures: the text metrics of the block still count
        let (tr, size) = text_run(&block.style_at(start), block.kind, 1, fonts);
        let m = ts.shape_line(" ".into(), size, &[tr], None);
        ascent = ascent.max(m.ascent);
        descent = descent.max(m.descent);
    }
    let text_h = ascent + descent;
    let height = text_h * LINE_FACTOR;
    let baseline = (height - text_h) / 2. + ascent;
    let mut pieces = pieces;
    for p in &mut pieces {
        p.x += x0;
    }
    LineBox {
        block: bi,
        start,
        end,
        y: px(0.),
        height,
        baseline,
        x0,
        pieces,
        wrapped,
        cell: None,
    }
}

fn align(line: &mut LineBox, align: Align, x0: Pixels, avail: Pixels) {
    let used = line.pieces.last().map_or(px(0.), |p| p.x + p.width - x0);
    let shift = match align {
        Align::Center => (avail - used) / 2.,
        Align::Right => avail - used,
        // justify stretches in the mail, in the editor it reads fine left aligned
        Align::Left | Align::Justify => px(0.),
    };
    if shift > px(0.) {
        for p in &mut line.pieces {
            p.x += shift;
        }
        line.x0 += shift;
    }
}

impl LineBox {
    /// Some of the line is between the two y.
    pub fn in_rows(&self, rows: &Range<Pixels>) -> bool {
        self.y + self.height >= rows.start && self.y <= rows.end
    }
}

impl Layout {
    /// The blocks with a line between the two y, in order, each once.
    pub fn blocks_in(&self, rows: &Range<Pixels>) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .lines
            .iter()
            .filter(|l| l.in_rows(rows))
            .map(|l| l.block)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn x_in_line(line: &LineBox, offset: usize) -> Pixels {
        for p in &line.pieces {
            if offset >= p.range.start && offset <= p.range.end {
                return match &p.shaped {
                    Some(s) => p.x + s.x_for_index(offset - p.range.start),
                    None if offset == p.range.start => p.x,
                    None => p.x + p.width,
                };
            }
        }
        line.pieces.last().map_or(line.x0, |p| p.x + p.width)
    }

    /// The line a position shows on. At a wrap the caret goes to the next line.
    pub fn line_of(&self, pos: Pos) -> Option<usize> {
        let mut last = None;
        for (i, l) in self.lines.iter().enumerate() {
            if l.block == pos.block && pos.offset >= l.start && pos.offset <= l.end {
                if pos.offset < l.end || !l.wrapped {
                    return Some(i);
                }
                last = Some(i);
            }
        }
        last
    }

    /// Top-left of the caret and its height, from the top-left of the editor.
    pub fn caret(&self, pos: Pos) -> Option<(Point<Pixels>, Pixels)> {
        let i = self.line_of(pos)?;
        let l = &self.lines[i];
        Some((Point::new(Self::x_in_line(l, pos.offset), l.y), l.height))
    }

    /// The picture under a point (editor coordinates): where it starts in the text.
    pub fn picture_at(&self, p: Point<Pixels>) -> Option<Pos> {
        self.lines.iter().find_map(|line| {
            let base = line.y + line.baseline;
            line.pieces.iter().find_map(|piece| {
                let inside = piece.image.is_some()
                    && p.x >= piece.x
                    && p.x < piece.x + piece.width
                    && p.y >= base - piece.ascent
                    && p.y < base;
                inside.then(|| Pos::new(line.block, piece.range.start))
            })
        })
    }

    /// Box of the picture that starts at `pos`, without the room for its shadow: x, y,
    /// width, height.
    pub fn picture_box(&self, pos: Pos) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        self.lines
            .iter()
            .filter(|l| l.block == pos.block)
            .find_map(|line| {
                let base = line.y + line.baseline;
                line.pieces
                    .iter()
                    .find(|p| p.image.is_some() && p.range.start == pos.offset)
                    .map(|p| {
                        let fx = p.image.as_ref().and_then(|i| i.fx);
                        let m = fx.map(|f| picfx::shadow_margins(&f));
                        let (l, t, r, b) =
                            m.map_or((0., 0., 0., 0.), |m| (m.left, m.top, m.right, m.bottom));
                        (
                            p.x + px(l),
                            base - p.ascent + px(t),
                            p.width - px(l + r),
                            p.ascent - px(t + b),
                        )
                    })
            })
    }

    /// The position under a point (editor coordinates).
    pub fn hit(&self, p: Point<Pixels>) -> Pos {
        if let Some(t) = self.tables.iter().find(|t| p.y >= t.top && p.y < t.bottom)
            && let Some(pos) = self.hit_table(t, p)
        {
            return pos;
        }
        // the lines outside tables go down the page in order, table lines do not
        let flow: Vec<&LineBox> = self.lines.iter().filter(|l| l.cell.is_none()).collect();
        let lines: Vec<&LineBox> = if flow.is_empty() {
            self.lines.iter().collect()
        } else {
            flow
        };
        let Some(first) = lines.first().copied() else {
            return Pos::default();
        };
        let line = lines
            .iter()
            .copied()
            .find(|l| p.y < l.y + l.height)
            .unwrap_or_else(|| lines.last().copied().unwrap_or(first));
        if p.y < first.y {
            return Pos::new(first.block, first.start);
        }
        Pos::new(line.block, Self::offset_in_line(line, p.x))
    }

    /// The cell under the point, then the line in it.
    fn hit_table(&self, t: &TableBox, p: Point<Pixels>) -> Option<Pos> {
        let cols = t.cols.max(1);
        let rows = t.ys.len().saturating_sub(1).max(1);
        let col =
            t.xs.windows(2)
                .position(|w| p.x < w[1])
                .unwrap_or(cols - 1)
                .min(cols - 1);
        let row =
            t.ys.windows(2)
                .position(|w| p.y < w[1])
                .unwrap_or(rows - 1)
                .min(rows - 1);
        let range = t.cells.get(row * cols + col)?.clone();
        let lines = self.lines.get(range)?;
        let line = lines
            .iter()
            .find(|l| p.y < l.y + l.height)
            .or_else(|| lines.last())?;
        Some(Pos::new(line.block, Self::offset_in_line(line, p.x)))
    }

    /// The line to go to in a cell of table `ti`: its first line going down, its last
    /// going up. The column is the one under `x`.
    fn line_in_cell(&self, ti: usize, row: usize, x: Pixels, down: bool) -> Option<usize> {
        let t = self.tables.get(ti)?;
        let cols = t.cols.max(1);
        let col =
            t.xs.windows(2)
                .position(|w| x < w[1])
                .unwrap_or(cols - 1)
                .min(cols - 1);
        let r = t.cells.get(row * cols + col)?;
        if r.start >= r.end {
            return None;
        }
        Some(if down { r.start } else { r.end - 1 })
    }

    /// Up or down from line `i` that is in cell `ci` of table `ti`.
    fn vertical_in_table(
        &self,
        i: usize,
        ti: usize,
        ci: usize,
        x: Pixels,
        down: bool,
    ) -> Option<usize> {
        let t = self.tables.get(ti)?;
        let range = t.cells.get(ci)?.clone();
        let j = if down { Some(i + 1) } else { i.checked_sub(1) };
        // first the other lines of this cell
        if let Some(j) = j
            && range.contains(&j)
        {
            return Some(j);
        }
        let cols = t.cols.max(1);
        let rows = t.ys.len().saturating_sub(1).max(1);
        let row = ci / cols;
        let next_row = if down {
            Some(row + 1)
        } else {
            row.checked_sub(1)
        };
        if let Some(r) = next_row.filter(|r| *r < rows) {
            let col = ci % cols;
            let cell = t.cells.get(r * cols + col)?;
            if cell.start < cell.end {
                return Some(if down { cell.start } else { cell.end - 1 });
            }
            return self.line_in_cell(ti, r, x, down);
        }
        // out of the table, under or above it
        let first = t
            .cells
            .iter()
            .filter(|c| c.start < c.end)
            .map(|c| c.start)
            .min()?;
        let last = t
            .cells
            .iter()
            .filter(|c| c.start < c.end)
            .map(|c| c.end)
            .max()?;
        if down {
            Some(last)
        } else {
            first.checked_sub(1)
        }
    }

    fn offset_in_line(line: &LineBox, x: Pixels) -> usize {
        for piece in &line.pieces {
            if x < piece.x + piece.width {
                return match &piece.shaped {
                    _ if x <= piece.x => piece.range.start,
                    Some(s) => piece.range.start + s.closest_index_for_x(x - piece.x),
                    None if x < piece.x + piece.width / 2. => piece.range.start,
                    None => piece.range.end,
                };
            }
        }
        // past the end of a wrapped line: before its last char (the space it broke at),
        // the editor rounds this down to a char boundary
        if line.wrapped {
            return line.end.saturating_sub(1).max(line.start);
        }
        line.end
    }

    /// Same x one line up or down. None at the top or bottom.
    pub fn vertical(&self, pos: Pos, goal_x: Pixels, down: bool) -> Option<Pos> {
        let i = self.line_of(pos)?;
        let mut j = match self.lines.get(i)?.cell {
            Some((ti, ci)) => self.vertical_in_table(i, ti, ci, goal_x, down)?,
            None if down => i + 1,
            None => i.checked_sub(1)?,
        };
        // into a table from above or below: the cell under the goal x
        if self.lines.get(i)?.cell.map(|c| c.0) != self.lines.get(j)?.cell.map(|c| c.0)
            && let Some((ti, _)) = self.lines.get(j)?.cell
            && let Some(t) = self.tables.get(ti)
        {
            let rows = t.ys.len().saturating_sub(1).max(1);
            let row = if down { 0 } else { rows - 1 };
            if let Some(k) = self.line_in_cell(ti, row, goal_x, down) {
                j = k;
            }
        }
        let line = self.lines.get(j)?;
        Some(Pos::new(line.block, Self::offset_in_line(line, goal_x)))
    }

    /// PgUp and PgDn: line by line until `step` high is passed, at the same x. The
    /// same pos when there is no line further.
    pub fn page(&self, pos: Pos, goal_x: Pixels, down: bool, step: Pixels) -> Option<Pos> {
        let start_y = self.caret(pos)?.0.y;
        let mut p = pos;
        // never more steps as there are lines, also with a table that loops
        for _ in 0..=self.lines.len() {
            let Some(q) = self.vertical(p, goal_x, down) else { break };
            if q == p {
                break;
            }
            p = q;
            let y = self.caret(p)?.0.y;
            if (y - start_y).abs() >= step {
                break;
            }
        }
        Some(p)
    }

    /// Start and end of the visual line of `pos`, for Home and End.
    pub fn line_bounds(&self, pos: Pos) -> Option<(Pos, Pos)> {
        let l = &self.lines[self.line_of(pos)?];
        let end = if l.wrapped {
            l.end.saturating_sub(1).max(l.start)
        } else {
            l.end
        };
        Some((Pos::new(l.block, l.start), Pos::new(l.block, end)))
    }

    /// Rectangles (x, y, w, h) that show the selection between a and b.
    pub fn selection_rects(&self, a: Pos, b: Pos) -> Vec<(Pixels, Pixels, Pixels, Pixels)> {
        let mut out = Vec::new();
        for l in &self.lines {
            let line_start = Pos::new(l.block, l.start);
            let line_end = Pos::new(l.block, l.end);
            if line_end < a || line_start > b {
                continue;
            }
            // starts right at the wrap of this line: nothing of it is picked, else a
            // word at the start of the next line got a bit of red line here too
            if a == line_end && l.end > l.start && b > line_end {
                continue;
            }
            let from = if a > line_start { a.offset } else { l.start };
            let to = if b < line_end { b.offset } else { l.end };
            let x1 = Self::x_in_line(l, from);
            let mut x2 = Self::x_in_line(l, to);
            // the selection goes on past this line: show the line break too
            if b > line_end {
                x2 += px(6.);
            }
            if x2 > x1 {
                out.push((x1, l.y, x2 - x1, l.height));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_break_after_spaces() {
        let c = chunks("ab cd  ef");
        assert_eq!(c, vec![0..3, 3..7, 7..9]);
        assert!(chunks("").is_empty());
        assert_eq!(chunks("  x"), vec![0..2, 2..3]);
    }

    #[test]
    fn pictures_fit() {
        let fit = |w, h, a| picfx::image_size(w, h, None, a);
        assert_eq!(fit(1000., 500., 500.), (500., 250.));
        assert_eq!(fit(100., 2000., 500.), (24., 480.));
        assert_eq!(fit(10., 10., 500.), (10., 10.));
    }

    #[test]
    fn light_highlights_keep_dark_text() {
        let underlined = Style {
            underline: true,
            strike: true,
            bold: true,
            highlight: Some(0xffff00),
            ..Style::default()
        };
        let m = marker_style(underlined.clone());
        assert!(!m.underline && !m.strike && m.highlight.is_none());
        assert_eq!(m.bold, underlined.bold, "the dot stays as bold as the text");
        assert!(light_marker(0xffff00));
        assert!(light_marker(0x00ff00));
        assert!(light_marker(0xd9d9d9));
        assert!(!light_marker(0x003966));
    }

    #[test]
    fn ink_lightens_dark_text_only_on_the_dark_page() {
        assert_eq!(ink(0x000000, false), 0x000000);
        assert_eq!(ink(0x000000, true), 0xe6e6e6);
        assert_eq!(ink(0x0563c1, true), 0x6cb6ff);
        // light colours stay
        assert_eq!(ink(0xffd700, true), 0xffd700);
        // a middle red gets lighter, still red
        let red = ink(0xa00000, true);
        assert!(red >> 16 > 0xa0 && red & 0xff < 0x90);
    }
}
