// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Draw in a mail, like the Draw tab of outlook: pens and a highlighter on a canvas,
//! the eraser takes a whole line away. "Insert drawing" makes a png of it and puts that
//! in the text as a picture, so it goes out like any other picture in the mail.

use lang::tr;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, Div, Hsla, InteractiveElement as _, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, PathBuilder, Pixels, Point, Styled as _, Window, canvas,
    div, point, px,
};
use gpui_kit::component::v_flex;

use super::ComposeView;
use crate::theme::Palette;

/// height of the canvas on screen (logical px)
pub(crate) const CANVAS_HEIGHT: f32 = 320.;
/// more points in one line is someone holding the button down for minutes
const MAX_POINTS: usize = 20_000;
const MAX_STROKES: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Tool {
    #[default]
    Black,
    Red,
    Highlighter,
    Eraser,
}

impl Tool {
    /// colour (rgba 0..255) and width of what it draws out of the box
    pub(crate) fn ink(self) -> ([u8; 4], f32) {
        match self {
            Tool::Black => ([20, 20, 20, 255], 3.),
            Tool::Red => ([210, 30, 30, 255], 3.),
            // see-through yellow, wide, like a marker
            Tool::Highlighter => ([255, 230, 0, 110], 16.),
            Tool::Eraser => ([0, 0, 0, 0], 0.),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stroke {
    rgba: [u8; 4],
    width: f32,
    points: Vec<(f32, f32)>,
}

#[derive(Default)]
pub(crate) struct DrawState {
    pub open: bool,
    pub tool: Tool,
    /// colour and width each pen has now, see draw_pens.rs
    pub pens: super::draw_pens::Pens,
    strokes: Vec<Stroke>,
    /// what the eraser or Undo took away, for Redo
    undone: Vec<Stroke>,
    drawing: bool,
    /// where the canvas is on screen and how big, set while painting
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl DrawState {
    pub(crate) fn opened(open: bool) -> Self {
        Self {
            open,
            ..Self::default()
        }
    }
}

fn hsla(rgba: [u8; 4]) -> Hsla {
    gpui::Rgba {
        r: f32::from(rgba[0]) / 255.,
        g: f32::from(rgba[1]) / 255.,
        b: f32::from(rgba[2]) / 255.,
        a: f32::from(rgba[3]) / 255.,
    }
    .into()
}

/// The line nearest to a point, when it is close enough for the eraser.
fn hit_stroke(strokes: &[Stroke], x: f32, y: f32) -> Option<usize> {
    strokes.iter().rposition(|s| {
        let reach = (s.width / 2. + 6.).powi(2);
        s.points
            .iter()
            .any(|(px, py)| (px - x).powi(2) + (py - y).powi(2) <= reach)
    })
}

/// white room around the drawing in the png (px)
const MARGIN: f32 = 12.;

/// The part of the canvas with ink on it plus a small margin: x, y, width, height.
/// None when nothing of it falls on the canvas.
fn ink_box(strokes: &[Stroke], w: u32, h: u32) -> Option<(f32, f32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for s in strokes {
        let r = s.width / 2. + MARGIN;
        for &(x, y) in &s.points {
            x0 = x0.min(x - r);
            y0 = y0.min(y - r);
            x1 = x1.max(x + r);
            y1 = y1.max(y + r);
        }
    }
    let (x0, y0) = (x0.max(0.).floor(), y0.max(0.).floor());
    let (x1, y1) = (x1.min(w as f32).ceil(), y1.min(h as f32).ceil());
    (x1 - x0 >= 1. && y1 - y0 >= 1.).then_some((x0, y0, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// The drawing as a png, white behind it, cut to where the ink is (the whole canvas
/// is the full width of the mail, mostly empty: it went out as a wide white strip
/// where the lines got lost when a mail program made it smaller). None for an
/// empty drawing.
pub(crate) fn to_png(strokes: &[Stroke], w: u32, h: u32) -> Option<Vec<u8>> {
    if strokes.is_empty() || w == 0 || h == 0 {
        return None;
    }
    let (ox, oy, w, h) = ink_box(strokes, w, h)?;
    let strokes: Vec<Stroke> = strokes
        .iter()
        .map(|s| Stroke {
            points: s.points.iter().map(|&(x, y)| (x - ox, y - oy)).collect(),
            ..s.clone()
        })
        .collect();
    let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]));
    for s in &strokes {
        // a highlighter line is laid down once, not darker where it overlaps itself
        let mut covered = vec![false; (w * h) as usize];
        let r = (s.width / 2.).max(0.5);
        let mut stamp = |cx: f32, cy: f32, img: &mut image::RgbaImage| {
            let (x0, x1) = (
                (cx - r).floor().max(0.) as u32,
                (cx + r).ceil().min((w - 1) as f32) as u32,
            );
            let (y0, y1) = (
                (cy - r).floor().max(0.) as u32,
                (cy + r).ceil().min((h - 1) as f32) as u32,
            );
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                    if dx * dx + dy * dy > r * r {
                        continue;
                    }
                    let i = (y * w + x) as usize;
                    if covered[i] {
                        continue;
                    }
                    covered[i] = true;
                    let a = f32::from(s.rgba[3]) / 255.;
                    let p = img.get_pixel_mut(x, y);
                    for c in 0..3 {
                        let under = f32::from(p.0[c]);
                        p.0[c] = (under * (1. - a) + f32::from(s.rgba[c]) * a).round() as u8;
                    }
                }
            }
        };
        let mut last: Option<(f32, f32)> = None;
        for &(x, y) in &s.points {
            match last {
                // stamps along the line, close enough to look solid
                Some((lx, ly)) => {
                    let steps =
                        ((x - lx).hypot(y - ly) / (r * 0.5).max(0.5)).ceil().max(1.) as usize;
                    for k in 1..=steps.min(4_000) {
                        let t = k as f32 / steps as f32;
                        stamp(lx + (x - lx) * t, ly + (y - ly) * t, &mut img);
                    }
                }
                None => stamp(x, y, &mut img),
            }
            last = Some((x, y));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

impl ComposeView {
    pub(crate) fn draw_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.draw.tool = tool;
        self.draw.open = true;
        cx.notify();
    }

    pub(crate) fn draw_undo(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.draw.strokes.pop() {
            self.draw.undone.push(s);
        }
        cx.notify();
    }

    pub(crate) fn draw_redo(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.draw.undone.pop() {
            self.draw.strokes.push(s);
        }
        cx.notify();
    }

    pub(crate) fn draw_toggle_canvas(&mut self, cx: &mut Context<Self>) {
        self.draw.open = !self.draw.open;
        cx.notify();
    }

    pub(crate) fn draw_clear(&mut self, cx: &mut Context<Self>) {
        self.draw.strokes.clear();
        self.draw.undone.clear();
        cx.notify();
    }

    /// Size for the png: the canvas on screen, or when it is closed (bounds zero) as
    /// big as the ink reaches, so a hidden canvas still gives a picture.
    fn draw_size(&self) -> (u32, u32) {
        let size = self.draw.bounds.get().size;
        canvas_size((f32::from(size.width), f32::from(size.height)), &self.draw.strokes)
    }

    /// Ink still on the canvas when the mail goes out: it goes along. People draw and
    /// press Send, they do not know about "Insert drawing" (it got lost three times).
    /// HTML: into the text as a picture. Plain text: as a png attachment.
    pub(crate) fn draw_flush(&mut self, cx: &mut Context<Self>) {
        if self.draw.strokes.is_empty() {
            return;
        }
        if self.html {
            self.draw_insert(cx);
            return;
        }
        let (w, h) = self.draw_size();
        if let Some(bytes) = to_png(&self.draw.strokes, w, h) {
            let n = self.attachments.len() + 1;
            self.attachments.push(mail::Attachment {
                name: format!("drawing{n}.png"),
                content_type: "image/png".into(),
                bytes,
                inline_id: None,
            });
            self.draw.strokes.clear();
            self.draw.undone.clear();
            self.draw.open = false;
        }
    }

    /// The drawing into the text as a picture, the canvas empty again.
    pub(crate) fn draw_insert(&mut self, cx: &mut Context<Self>) {
        if !self.html {
            self.error = Some(tr!("A drawing in the text needs HTML, turn HTML on").into());
            cx.notify();
            return;
        }
        let (w, h) = self.draw_size();
        let Some(bytes) = to_png(&self.draw.strokes, w, h) else {
            self.error = Some(tr!("Draw something first").into());
            cx.notify();
            return;
        };
        let n = self.attachments.len() + 1;
        let cid = format!(
            "drawing{n}.{}@kopermail",
            chrono::Utc::now().timestamp_millis()
        );
        let file = mail::Attachment {
            name: format!("drawing{n}.png"),
            content_type: "image/png".into(),
            bytes,
            inline_id: Some(cid.clone()),
        };
        match super::picture_of(&file) {
            Some(pic) => {
                self.editor
                    .update(cx, |e, cx| e.insert_picture(&cid, pic, cx));
                self.attachments.push(file);
                self.draw.strokes.clear();
                self.draw.undone.clear();
                self.draw.open = false;
            }
            None => self.error = Some(tr!("The drawing could not be made into a picture").into()),
        }
        cx.notify();
    }

    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        let o = self.draw.bounds.get().origin;
        (f32::from(at.x - o.x), f32::from(at.y - o.y))
    }

    fn draw_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let (x, y) = self.local(ev.position);
        if self.draw.tool == Tool::Eraser {
            if let Some(i) = hit_stroke(&self.draw.strokes, x, y) {
                let s = self.draw.strokes.remove(i);
                self.draw.undone.push(s);
            }
            self.draw.drawing = true;
        } else if self.draw.strokes.len() < MAX_STROKES {
            let (rgba, width) = self.draw.pens.ink(self.draw.tool);
            self.draw.strokes.push(Stroke {
                rgba,
                width,
                points: vec![(x, y)],
            });
            self.draw.undone.clear();
            self.draw.drawing = true;
        }
        cx.notify();
    }

    fn draw_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.draw.drawing {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.draw.drawing = false;
            return;
        }
        let (x, y) = self.local(ev.position);
        if self.draw.tool == Tool::Eraser {
            if let Some(i) = hit_stroke(&self.draw.strokes, x, y) {
                let s = self.draw.strokes.remove(i);
                self.draw.undone.push(s);
                cx.notify();
            }
            return;
        }
        if let Some(s) = self.draw.strokes.last_mut()
            && s.points.len() < MAX_POINTS
        {
            s.points.push((x, y));
            cx.notify();
        }
    }

    /// The canvas over the width of the mail, a thin frame around it.
    pub(crate) fn draw_canvas(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.draw.open {
            return None;
        }
        let strokes = self.draw.strokes.clone();
        let bounds = self.draw.bounds.clone();
        let paint = canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, _| {
                for s in &strokes {
                    let mut path = PathBuilder::stroke(px(s.width));
                    let mut it = s.points.iter();
                    let Some(&(x, y)) = it.next() else {
                        continue;
                    };
                    path.move_to(point(b.origin.x + px(x), b.origin.y + px(y)));
                    // one dot is a short line, else nothing shows
                    path.line_to(point(b.origin.x + px(x + 0.5), b.origin.y + px(y + 0.5)));
                    for &(x, y) in it {
                        path.line_to(point(b.origin.x + px(x), b.origin.y + px(y)));
                    }
                    if let Ok(built) = path.build() {
                        window.paint_path(built, hsla(s.rgba));
                    }
                }
            },
        )
        .size_full();
        Some(
            v_flex().px_4().pb_2().child(
                div()
                    .id("draw-canvas")
                    .h(px(CANVAS_HEIGHT))
                    .w_full()
                    .bg(gpui::white())
                    .border_1()
                    .border_color(p.accent)
                    .rounded_sm()
                    .cursor(gpui::CursorStyle::Crosshair)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, ev: &MouseDownEvent, _: &mut Window, cx| {
                            v.draw_down(ev, cx)
                        }),
                    )
                    .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| v.draw_move(ev, cx)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            v.draw.drawing = false;
                            cx.notify();
                        }),
                    )
                    .child(paint),
            ),
        )
    }
}

/// The picture size for the ink: the canvas, and at least as far as the strokes go (a
/// closed canvas has no size, the ink still counts). Kept between 1 and 4000 px.
fn canvas_size(canvas: (f32, f32), strokes: &[Stroke]) -> (u32, u32) {
    let (mut w, mut h) = canvas;
    for s in strokes {
        for &(x, y) in &s.points {
            w = w.max(x + s.width + 8.);
            h = h.max(y + s.width + 8.);
        }
    }
    let clamp = |v: f32| if v.is_finite() { v.clamp(1., 4000.) as u32 } else { 1 };
    (clamp(w), clamp(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_follows_the_ink_also_on_a_closed_canvas() {
        let s = Stroke { rgba: [0, 0, 0, 255], width: 4., points: vec![(10., 10.), (90., 30.)] };
        // closed: zero bounds, the strokes give the size
        assert_eq!(canvas_size((0., 0.), std::slice::from_ref(&s)), (102, 42));
        // an open canvas bigger than the ink keeps its size
        assert_eq!(canvas_size((600., 300.), &[s]), (600, 300));
        assert_eq!(canvas_size((0., 0.), &[]), (1, 1));
        assert_eq!(canvas_size((f32::NAN, 1e9), &[]), (1, 4000));
    }

    #[test]
    fn a_line_becomes_a_png_with_ink_on_it() {
        let s = Stroke {
            rgba: [0, 0, 0, 255],
            width: 4.,
            points: vec![(10., 10.), (90., 10.)],
        };
        let png = to_png(&[s], 100, 40).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(50, 10).0, [0, 0, 0, 255]);
        assert_eq!(img.get_pixel(50, 22).0, [255, 255, 255, 255]);
        assert!(to_png(&[], 100, 40).is_none());
    }

    #[test]
    fn the_png_is_only_the_drawn_part_of_a_wide_canvas() {
        // a small cross in the middle of a canvas as wide as a big screen
        let line = |a: (f32, f32), b: (f32, f32)| Stroke {
            rgba: [20, 20, 20, 255],
            width: 3.,
            points: vec![a, b],
        };
        let strokes = [line((900., 100.), (1000., 200.)), line((900., 200.), (1000., 100.))];
        let png = to_png(&strokes, 2400, 320).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        // 100 px of drawing plus the margin and the line, not 2400 px of white
        assert!(img.width() < 140 && img.height() < 140, "{:?}", img.dimensions());
        let ink = img.pixels().filter(|p| p.0[0] < 128).count();
        assert!(ink > 300, "the lines are in the png: {ink} dark pixels");
        // the middle of the cross is still in the middle
        let (cx, cy) = (img.width() / 2, img.height() / 2);
        assert!(img.get_pixel(cx, cy).0[0] < 128);
        // ink outside the canvas is cut off, nothing at all on it gives no png
        assert!(to_png(&[line((-50., -50.), (-40., -40.))], 200, 100).is_none());
    }

    #[test]
    fn eraser_finds_the_line_under_it() {
        let s = Stroke {
            rgba: [0, 0, 0, 255],
            width: 3.,
            points: vec![(10., 10.), (20., 20.)],
        };
        assert_eq!(hit_stroke(std::slice::from_ref(&s), 11., 12.), Some(0));
        assert_eq!(hit_stroke(&[s], 80., 80.), None);
    }

    #[test]
    fn highlighter_does_not_get_darker_on_itself() {
        let s = Stroke {
            rgba: [255, 230, 0, 110],
            width: 10.,
            points: vec![(10., 10.), (40., 10.), (10., 10.)],
        };
        let png = to_png(&[s], 60, 30).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        let once = img.get_pixel(25, 10).0;
        assert!(once[2] > 100, "blue under yellow stays light: {once:?}");
    }
}
