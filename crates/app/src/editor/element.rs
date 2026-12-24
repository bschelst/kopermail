// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Paints the editor: white page, selection, text, list markers, quote bars, pictures and
//! the caret. The height follows the text, the window around it scrolls.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Corners, ElementId, ElementInputHandler, Entity, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, SharedString, Style, TextAlign,
    TextRun, Window, fill, px, relative, rgb, size,
};

use super::layout::{self, Fonts, Layout, Picture};
use super::{Bake, BakeCache, BakeKey, Cache, RichEditor, picfx};
use std::collections::HashMap;

const MIN_HEIGHT: f32 = 120.;
/// layouts at other widths kept beside the one painted
const OTHER_WIDTHS: usize = 3;

pub struct EditorElement {
    editor: Entity<RichEditor>,
    placeholder: &'static str,
}

impl EditorElement {
    pub fn new(editor: Entity<RichEditor>, placeholder: &'static str) -> Self {
        Self {
            editor,
            placeholder,
        }
    }
}

/// Lay out again only when the text or the width changed.
fn ensure(
    cache: &Rc<RefCell<Cache>>,
    doc: &richtext::Doc,
    version: u64,
    pictures: &HashMap<String, Picture>,
    width: Pixels,
    dark: bool,
    window: &mut Window,
) -> Pixels {
    let mut c = cache.borrow_mut();
    if c.fonts.is_none() {
        c.fonts = Some(Fonts::new(window));
    }
    let vars = c.vars;
    if let Some(f) = c.fonts.as_mut() {
        f.dark = dark;
        f.vars = vars;
    }
    let stale = c.layout.is_none() || c.version != version || (c.width - width).abs() > px(0.5);
    // the flex layout asks a few widths a frame: one of those laid out before is kept
    if stale && let Some(i) = c.others.iter().position(|(w, v, _)| *v == version && (*w - width).abs() <= px(0.5)) {
        let (w, v, l) = c.others.swap_remove(i);
        let c = &mut *c;
        if let Some(old) = c.layout.replace(l) {
            c.others.push((c.width, c.version, old));
        }
        c.width = w;
        c.version = v;
    } else if stale {
        let c = &mut *c;
        let fonts = c.fonts.as_ref().expect("fonts set above");
        let t = std::time::Instant::now();
        let l = layout::layout(doc, width, pictures, fonts, &mut c.memo, &mut c.shapes, window);
        let ms = t.elapsed().as_millis();
        if ms > 50 {
            tracing::info!("editor laid out in {ms} ms at {width:?}");
        } else {
            tracing::debug!(target: "perf", "editor laid out in {} us at {width:?}", t.elapsed().as_micros());
        }
        if let Some(old) = c.layout.replace(l) {
            c.others.push((c.width, c.version, old));
        }
        // other widths of older text are no use anymore
        c.others.retain(|(_, v, _)| *v == version);
        if c.others.len() > OTHER_WIDTHS {
            c.others.remove(0);
        }
        c.width = width;
        c.version = version;
    }
    c.layout.as_ref().map_or(px(MIN_HEIGHT), |l| l.height)
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for EditorElement {
    type RequestLayoutState = ();
    /// grab spots on the corners of the selected picture, with their cursor
    type PrepaintState = Vec<(gpui::Hitbox, gpui::CursorStyle)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let editor = self.editor.clone();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, avail, window, cx| {
            let e = editor.read(cx);
            let width = match (known.width, avail.width) {
                (Some(w), _) | (None, AvailableSpace::Definite(w)) => w,
                // a size probe (min or max content): the layout there is, laying out
                // at a made up width and then at the real one did it twice a frame
                // nothing laid out yet: the least height, the real width comes next
                _ => match e.cache.borrow().layout.as_ref() {
                    Some(l) => return size(e.cache.borrow().width, l.height.max(px(MIN_HEIGHT))),
                    None => return size(px(640.), px(MIN_HEIGHT)),
                },
            };
            let h = ensure(&e.cache, &e.doc, e.version, &e.pictures, width, e.dark, window);
            size(width, h.max(px(MIN_HEIGHT)))
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let e = self.editor.read(cx);
        ensure(
            &e.cache,
            &e.doc,
            e.version,
            &e.pictures,
            bounds.size.width,
            e.dark,
            window,
        );
        e.cache.borrow_mut().origin = bounds.origin;
        // the handles get a resize cursor, a press there pulls the picture
        let Some((at, _, _)) = e.selected_picture() else {
            return Vec::new();
        };
        let Some(pic_box) = e.cache.borrow().layout.as_ref().and_then(|l| l.picture_box(at)) else {
            return Vec::new();
        };
        let g = super::pic_resize::grab();
        super::pic_resize::corners(pic_box)
            .into_iter()
            .map(|(c, p)| {
                let r = Bounds::new(bounds.origin + p - Point::new(g, g), size(g * 2., g * 2.));
                (window.insert_hitbox(r, gpui::HitboxBehavior::Normal), c.cursor())
            })
            .collect()
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        handles: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (hitbox, cursor) in handles.iter() {
            window.set_cursor_style(*cursor, hitbox);
        }
        let editor = self.editor.read(cx);
        let focused = editor.focus.is_focused(window);
        let dark = editor.dark;
        let (a, b) = editor.selection();
        let head = editor.head;
        // only what is in sight is painted and checked, a long mail did all of it on
        // every frame
        let rows = visible_rows(window.content_mask().bounds, bounds.origin);
        // the paragraphs for the spelling, taken now: the editor can not stay borrowed
        let texts: Vec<(usize, String, Vec<std::ops::Range<usize>>)> = if crate::spell::get().is_some() {
            let shown = editor.cache.borrow().layout.as_ref().map(|l| l.blocks_in(&rows)).unwrap_or_default();
            let blocks = &editor.doc.blocks;
            let text_of = |i: usize| blocks.get(i).map(richtext::Block::text);
            // the quoted original of a reply is the other person's text: not checked
            let quoted = shown.iter().max().and_then(|&m| crate::spell::quote_start(text_of, m));
            shown
                .into_iter()
                .filter(|&bi| quoted.is_none_or(|q| bi < q) && !crate::spell::in_quote_header(text_of, bi))
                .filter_map(|bi| blocks.get(bi).map(|b| (bi, b.text(), super::mention::link_spans(b))))
                .collect()
        } else {
            Vec::new()
        };
        let spell_lang = editor.spell_lang.clone();
        // a reply or forward starts with a empty line above the quote: with the cursor in
        // To that line was just white, the user did not see where to type. The hint goes
        // there too until the text gets the focus
        let first_open = editor.doc.blocks.first().is_some_and(|b| {
            b.is_empty() && b.kind == richtext::Kind::Paragraph && b.cell.is_none()
        });
        let empty = (editor.doc.is_empty() && editor.doc.blocks.len() == 1)
            || (first_open && editor.doc.blocks.len() > 1 && !focused);
        let baked = editor.baked.clone();
        // one picture selected: a frame with handles around it, no blue over it
        let picked = editor.selected_picture().map(|(at, _, _)| at);
        let cache = editor.cache.clone();
        let focus = editor.focus.clone();
        let cache = cache.borrow();
        let Some(l) = cache.layout.as_ref() else {
            return;
        };
        let o = bounds.origin;

        if a != b && picked.is_none() {
            for (x, y, w, h) in l.selection_rects(a, b) {
                let r = Bounds::new(o + Point::new(x, y), size(w, h));
                window.paint_quad(fill(r, rgb(match (focused, dark) {
                    (true, false) => 0xb4d5fe,
                    (false, false) => 0xdcdcdc,
                    (true, true) => 0x264f78,
                    (false, true) => 0x3a3d41,
                })));
            }
        }
        paint_tables(l, o, dark, window);
        for (x, top, bottom) in &l.bars {
            let r = Bounds::new(o + Point::new(*x, *top), size(px(2.), *bottom - *top));
            window.paint_quad(fill(r, rgb(if dark { 0x5a5a5a } else { 0xc8c8c8 })));
        }
        for m in l.markers.iter().filter(|m| rows.contains(&m.baseline_y)) {
            let at = o + Point::new(m.x, m.baseline_y - m.ascent);
            let h = m.shaped.ascent + m.shaped.descent;
            let _ = m.shaped.paint(at, h, TextAlign::Left, None, window, cx);
        }
        let missing = paint_lines(l, o, &rows, &baked, dark, window, cx);
        if let Some(at) = picked
            && let Some((x, y, w, h)) = l.picture_box(at)
        {
            paint_picked(Bounds::new(o + Point::new(x, y), size(w, h)), window);
        }
        // spelling: a red wavy line under wrong words, not under the word being typed
        if let Some(spell) = crate::spell::get() {
            let line = gpui::UnderlineStyle {
                thickness: px(1.),
                color: Some(rgb(0xe81123).into()),
                wavy: true,
            };
            for (bi, text, links) in &texts {
                let bi = *bi;
                for r in spell.misspelled_in(text, spell_lang.as_deref()) {
                    if head.block == bi && head.offset >= r.start && head.offset <= r.end {
                        continue;
                    }
                    if !super::mention::outside_links(&r, links) {
                        continue;
                    }
                    let a = richtext::Pos {
                        block: bi,
                        offset: r.start,
                    };
                    let b = richtext::Pos {
                        block: bi,
                        offset: r.end,
                    };
                    for (x, y, w, h) in l.selection_rects(a, b) {
                        window.paint_underline(o + Point::new(x, y + h - px(3.)), w, &line);
                    }
                }
            }
        }
        if empty {
            paint_placeholder(self.placeholder, l, o, window, cx);
        }
        // a selected picture has its frame, no caret next to it
        if focused
            && picked.is_none()
            && let Some((pt, h)) = l.caret(head)
        {
            let r = Bounds::new(o + pt, size(px(1.5), h));
            window.paint_quad(fill(r, rgb(if dark { 0xf0f0f0 } else { 0x000000 })));
        }
        drop(cache);
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        // also with nothing missing: then what is in sight is known again after a scroll
        self.editor
            .update(cx, |e, cx| e.bake_missing(missing, cx));
    }
}

/// The rows of the editor (from its top) that are in sight, with a margin.
fn visible_rows(clip: Bounds<Pixels>, origin: Point<Pixels>) -> std::ops::Range<Pixels> {
    let margin = px(200.);
    (clip.top() - origin.y - margin)..(clip.bottom() - origin.y + margin)
}

fn paint_lines(
    l: &Layout,
    o: Point<Pixels>,
    rows: &std::ops::Range<Pixels>,
    baked: &RefCell<BakeCache<Picture>>,
    dark: bool,
    window: &mut Window,
    cx: &mut App,
) -> Vec<BakeKey> {
    let mut missing = Vec::new();
    for line in l.lines.iter().filter(|line| line.in_rows(rows)) {
        let base = line.y + line.baseline;
        for p in &line.pieces {
            let r = Bounds::new(
                o + Point::new(p.x, base - p.ascent),
                size(p.width, p.ascent),
            );
            if let Some(s) = &p.shaped {
                let at = o + Point::new(p.x, base - p.ascent);
                let h = p.ascent + p.descent;
                let _ = s.paint_background(at, h, TextAlign::Left, None, window, cx);
                let _ = s.paint(at, h, TextAlign::Left, None, window, cx);
                continue;
            }
            // a picture with an effect: the baked one, the same pixels that are sent
            let fx = p.image.as_ref().and_then(|i| i.fx).filter(|f| f.draws());
            // on the dark page a shadow is lost: a piece of white page under it, most
            // people read the mail on white
            if dark && fx.is_some_and(|f| f.shadow) {
                let pad = px(6.);
                let paper = Bounds::new(
                    r.origin - Point::new(pad, pad),
                    size(r.size.width + pad * 2., r.size.height + pad * 2.),
                );
                window.paint_quad(fill(paper, rgb(0xffffff)).corner_radii(px(4.)));
            }
            if let (Some(fx), Some(img)) = (fx, &p.image) {
                let key = (
                    img.cid.clone(),
                    fx,
                    img.width.round() as u32,
                    img.height.round() as u32,
                );
                let found = baked.borrow().get(&key);
                // busy: the one of another size scaled, a resize does not flash
                let show = match found {
                    Some(Bake::Done(b)) => Some(b),
                    Some(Bake::Busy) => baked.borrow().other_size(&key),
                    Some(Bake::Failed) => None,
                    None => {
                        let other = baked.borrow().other_size(&key);
                        missing.push(key);
                        other
                    }
                };
                if let Some(data) = show.and_then(|b| b.image.use_render_image(window, cx)) {
                    let _ = window.paint_image(r, r, Corners::default(), data, 0, false);
                    continue;
                }
            }
            // plain, or the effect is still being drawn: the picture where it sits
            let inner = match (fx, &p.image) {
                (Some(fx), Some(img)) => {
                    let m = picfx::shadow_margins(&fx);
                    let f = picfx::frame_width(&fx);
                    Bounds::new(
                        r.origin + Point::new(px(m.left + f), px(m.top + f)),
                        size(px(img.width), px(img.height)),
                    )
                }
                _ => r,
            };
            match &p.picture {
                // the picture decodes in the background, the next frame shows it
                Some(pic) => match pic.image.clone().use_render_image(window, cx) {
                    Some(data) => {
                        let _ = window.paint_image(inner, inner, Corners::default(), data, 0, false);
                    }
                    None => window.paint_quad(fill(inner, rgb(0xeeeeee))),
                },
                None => window.paint_quad(fill(inner, rgb(0xeeeeee))),
            }
        }
    }
    missing
}

/// The grid lines of the tables, 1px in the border colour of the page.
fn paint_tables(l: &Layout, o: Point<Pixels>, dark: bool, window: &mut Window) {
    let color = rgb(if dark { 0x5a5a5a } else { 0xc8c8c8 });
    for t in &l.tables {
        let (Some(top), Some(bottom)) = (t.ys.first(), t.ys.last()) else {
            continue;
        };
        let (Some(left), Some(right)) = (t.xs.first(), t.xs.last()) else {
            continue;
        };
        for x in &t.xs {
            let r = Bounds::new(o + Point::new(*x, *top), size(px(1.), *bottom - *top + px(1.)));
            window.paint_quad(fill(r, color));
        }
        for y in &t.ys {
            let r = Bounds::new(o + Point::new(*left, *y), size(*right - *left + px(1.), px(1.)));
            window.paint_quad(fill(r, color));
        }
    }
}

/// Frame and corner handles around the selected picture, like outlook.
fn paint_picked(r: Bounds<Pixels>, window: &mut Window) {
    let blue = rgb(0x0f6cbd);
    let frame = Bounds::new(
        r.origin - Point::new(px(2.), px(2.)),
        size(r.size.width + px(4.), r.size.height + px(4.)),
    );
    let mut q = gpui::outline(frame, blue, gpui::BorderStyle::Solid);
    q.border_widths = (2.).into();
    window.paint_quad(q);
    let hs = px(7.);
    for (x, y) in [
        (frame.left(), frame.top()),
        (frame.right(), frame.top()),
        (frame.left(), frame.bottom()),
        (frame.right(), frame.bottom()),
    ] {
        let h = Bounds::new(Point::new(x - hs / 2., y - hs / 2.), size(hs, hs));
        window.paint_quad(fill(h, gpui::white()));
        window.paint_quad(gpui::outline(h, blue, gpui::BorderStyle::Solid));
    }
}

fn paint_placeholder(
    text: &'static str,
    l: &Layout,
    o: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(line) = l.lines.first() else { return };
    let font = gpui::font(window.text_style().font_family.clone());
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(0x9a9a9a).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let s = window.text_system().shape_line(
        SharedString::from(text),
        layout::pt_to_px(11.),
        &[run],
        None,
    );
    let at = o + Point::new(line.x0, line.y + line.baseline - s.ascent);
    let h = s.ascent + s.descent;
    let _ = s.paint(at, h, TextAlign::Left, None, window, cx);
}
