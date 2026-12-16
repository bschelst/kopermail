// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Put the text in lines, tables and columns.

use super::*;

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
    memo: std::cell::RefCell<&'a mut super::super::memo::BlockMemo>,
    shapes: std::cell::RefCell<&'a mut super::super::memo::ShapeCache>,
}

pub fn layout(
    doc: &Doc,
    width: Pixels,
    pictures: &HashMap<String, Picture>,
    fonts: &Fonts,
    memo: &mut super::super::memo::BlockMemo,
    shapes: &mut super::super::memo::ShapeCache,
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
pub(super) fn chunks(text: &str) -> Vec<Range<usize>> {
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
