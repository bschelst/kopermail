// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The mail as a list of things to draw (boxes, borders, text, pictures) in css pixels,
//! for the app to show with its own elements instead of one picture. The order of the
//! list is the paint order of the document.
//!
//! Not done yet: gradients, shadows, background pictures, svg, transforms, clipping of
//! overflow, dotted or dashed borders (drawn solid) and collapsed table borders.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use blitz_dom::CopyStyleGetters as _;
use blitz_dom::{BaseDocument, Node, NodeData, NodeId};
use parley::layout::PositionedLayoutItem;
use session::RenderedMail;

/// no picture here (elements, `MAX_ITEMS` keeps the count sane), so a long mail can go
/// much further than the 12000 of a drawn picture before it is cut
const NATIVE_MAX_HEIGHT: u32 = 60_000;
use style::color::{AbsoluteColor, ColorSpace};
use style::properties::ComputedValues;
use style::properties::generated::longhands::visibility::computed_value::T as Visibility;
use style::values::computed::font::FontStyle;
use style::values::computed::{BorderCornerRadius, CSSPixelLength, TextDecorationLine};

/// the most things kept for one mail, a huge newsletter stays bounded
pub const MAX_ITEMS: usize = 50_000;
/// the most different pictures in one mail
const MAX_IMAGES: usize = 200;
/// all pictures of one mail together, in pixels (~160 MB rgba)
const MAX_IMAGE_PIXELS: u64 = 40_000_000;
/// how deep the tree is followed, a mail of 10.000 nested divs does not blow the stack
const MAX_DEPTH: usize = 400;
/// the longest font name taken over
const MAX_FAMILY: usize = 128;

/// A colour, every part 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// A piece of text on one line, all in one font and colour. Never wrapped.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub x: f32,
    /// top of the glyphs (baseline minus ascent)
    pub y: f32,
    pub w: f32,
    /// ascent plus descent of the font
    pub h: f32,
    pub baseline: f32,
    pub text: String,
    /// the font the layout really used, None when its name was not readable
    pub family: Option<String>,
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
    pub color: Rgba,
    pub underline: bool,
    pub strike: bool,
}

/// One thing to draw. Corners and sides go top-left, top-right, bottom-right,
/// bottom-left and top, right, bottom, left.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Rgba,
        radii: [f32; 4],
    },
    Border {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        widths: [f32; 4],
        colors: [Rgba; 4],
        radii: [f32; 4],
    },
    Text(TextRun),
    /// `picture` is the index in `Page::pictures`
    Image {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        picture: usize,
    },
}

/// A picture of the mail, as png (a picture used twice is here once).
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub png: Arc<Vec<u8>>,
}

/// The laid out mail. `mail` has the links and lines of text like `draw` gives, but
/// no picture (its png is empty).
#[derive(Clone, Debug)]
pub struct Page {
    pub mail: RenderedMail,
    pub items: Vec<Item>,
    pub pictures: Vec<Picture>,
}

/// Lay out `html` at `width` css pixels and give what to draw, no painting.
pub fn layout(html: &str, width: u32) -> Result<Page> {
    let mut doc = crate::open(html, width, 1.0)?;
    let content = doc.root_element().final_layout().size.height.ceil().max(1.) as u32;
    let height = content.clamp(1, NATIVE_MAX_HEIGHT);
    let cut = content > height;
    doc.set_viewport(crate::viewport(width, height, 1.0));
    doc.resolve(0.0);

    // a wide table runs past the pane: the page gets the width of what is in it (the
    // reader scrolls sideways), else all right of the pane was cut off
    let width = crate::content_width(&doc, width);
    let mut walk = Walk::new(&doc, width as f32, height as f32);
    walk.canvas();
    let root = doc.root_element().id;
    walk.node(root, 1.0, 0);
    let (links, text) = crate::boxes(&doc, height as f32);
    Ok(Page {
        mail: RenderedMail {
            png: Vec::new(),
            width,
            height,
            links,
            text,
            pictures: Vec::new(),
            cut,
        },
        items: walk.items,
        pictures: walk.pictures,
    })
}

struct Walk<'a> {
    doc: &'a BaseDocument,
    width: f32,
    max_y: f32,
    items: Vec<Item>,
    pictures: Vec<Picture>,
    /// blob id of a picture to its place in `pictures`
    seen: HashMap<u64, usize>,
    pixels: u64,
    fonts: HashMap<(u64, u32), Option<String>>,
    /// the node whose background is the background of the whole page
    canvas_node: Option<NodeId>,
}

impl<'a> Walk<'a> {
    fn new(doc: &'a BaseDocument, width: f32, max_y: f32) -> Self {
        Self {
            doc,
            width,
            max_y,
            items: Vec::new(),
            pictures: Vec::new(),
            seen: HashMap::new(),
            pixels: 0,
            fonts: HashMap::new(),
            canvas_node: None,
        }
    }

    fn push(&mut self, item: Item) {
        if self.items.len() < MAX_ITEMS {
            self.items.push(item);
        }
    }

    /// The page background: from <html>, or from <body> when html has none (like css).
    fn canvas(&mut self) {
        let root = self.doc.root_element();
        let own = root.primary_styles().map(|s| background(&s, 1.0));
        let node = if own.is_some_and(|c| c.a > 0.) {
            Some(root)
        } else {
            root.children
                .iter()
                .filter_map(|id| self.doc.get_node(*id))
                .find(|n| n.element_data().is_some_and(|e| &*e.name.local == "body"))
        };
        let Some(node) = node else {
            return;
        };
        self.canvas_node = Some(node.id);
        if let Some(color) = node.primary_styles().map(|s| background(&s, 1.0))
            && color.a > 0.
        {
            let (w, h) = (self.width, self.max_y);
            self.push(Item::Rect {
                x: 0.,
                y: 0.,
                w,
                h,
                color,
                radii: [0.; 4],
            });
        }
    }

    fn node(&mut self, id: NodeId, opacity: f32, depth: usize) {
        if depth > MAX_DEPTH || self.items.len() >= MAX_ITEMS {
            return;
        }
        let Some(node) = self.doc.get_node(id) else {
            return;
        };
        if !matches!(
            node.data,
            NodeData::Element(_) | NodeData::AnonymousBlock(_)
        ) || matches!(node.taffy_display(), taffy::Display::None)
        {
            return;
        }
        let Some(styles) = node.primary_styles() else {
            return;
        };
        if styles.get_inherited_box().visibility != Visibility::Visible {
            return;
        }
        let opacity = opacity * styles.get_effects().opacity.clamp(0., 1.);
        if opacity <= 0. {
            return;
        }
        let l = *node.final_layout();
        let at = node.absolute_position(0., 0.);
        let (x, y, w, h) = (at.x, at.y, l.size.width, l.size.height);
        if node.is_inline_with_only_block_children() {
            // an inline around blocks has no box of its own
        } else if y < self.max_y {
            let radii = radii(&styles, w, h);
            if self.canvas_node != Some(id) {
                let color = background(&styles, opacity);
                if color.a > 0. && w > 0. && h > 0. {
                    self.push(Item::Rect {
                        x,
                        y,
                        w,
                        h,
                        color,
                        radii,
                    });
                }
            }
            self.border(&styles, (x, y, w, h), &l, radii, opacity);
        }
        self.image(node, (x, y, w, h), &l);
        self.inline(node, (x, y), &l, opacity);
        self.children(node, opacity, depth);
    }

    fn border(
        &mut self,
        styles: &ComputedValues,
        (x, y, w, h): (f32, f32, f32, f32),
        l: &taffy::Layout,
        radii: [f32; 4],
        opacity: f32,
    ) {
        let widths = [l.border.top, l.border.right, l.border.bottom, l.border.left];
        if widths.iter().all(|b| *b <= 0.) {
            return;
        }
        let current = styles.clone_color();
        let b = styles.get_border();
        let colors = [
            &b.border_top_color,
            &b.border_right_color,
            &b.border_bottom_color,
            &b.border_left_color,
        ]
        .map(|c| rgba(&c.resolve_to_absolute(&current), opacity));
        if colors.iter().all(|c| c.a <= 0.) {
            return;
        }
        self.push(Item::Border {
            x,
            y,
            w,
            h,
            widths: widths.map(|v| v.max(0.)),
            colors,
            radii,
        });
    }

    /// An <img>: stretched over its content box (object-fit is not done).
    fn image(&mut self, node: &Node, (x, y, w, h): (f32, f32, f32, f32), l: &taffy::Layout) {
        let Some(img) = node.element_data().and_then(|e| e.raster_image_data()) else {
            return;
        };
        let (cx, cy) = (
            x + l.border.left + l.padding.left,
            y + l.border.top + l.padding.top,
        );
        let cw = w - l.border.left - l.padding.left - l.border.right - l.padding.right;
        let ch = h - l.border.top - l.padding.top - l.border.bottom - l.padding.bottom;
        if cw < 0.5 || ch < 0.5 || cy >= self.max_y {
            return;
        }
        let picture = match self.seen.get(&img.data.id()) {
            Some(i) => *i,
            None => {
                let px = u64::from(img.width) * u64::from(img.height);
                if self.pictures.len() >= MAX_IMAGES || self.pixels + px > MAX_IMAGE_PIXELS {
                    return;
                }
                let Some(png) = rgba_png(img.data.data(), img.width, img.height) else {
                    return;
                };
                self.pixels += px;
                self.pictures.push(Picture {
                    width: img.width,
                    height: img.height,
                    png: Arc::new(png),
                });
                self.seen.insert(img.data.id(), self.pictures.len() - 1);
                self.pictures.len() - 1
            }
        };
        self.push(Item::Image {
            x: cx,
            y: cy,
            w: cw,
            h: ch,
            picture,
        });
    }

    /// The text of an inline root: first the backgrounds of spans, then the text.
    fn inline(&mut self, node: &Node, (x, y): (f32, f32), l: &taffy::Layout, opacity: f32) {
        if !node.flags.is_inline_root() {
            return;
        }
        let Some(tl) = node
            .element_data()
            .and_then(|e| e.inline_layout_data.as_deref())
        else {
            return;
        };
        let sub = tl.content_box_subpixel_offset;
        let ox = x + l.padding.left + l.border.left + sub.x;
        let oy = y + l.padding.top + l.border.top + sub.y + tl.block_offset;
        for pass in [false, true] {
            for line in tl.layout.lines() {
                if oy + line.metrics().block_min_coord >= self.max_y {
                    break;
                }
                // a shaped run can hold more spans, each glyph run is one piece of it
                let mut piece: HashMap<usize, usize> = HashMap::new();
                for item in line.items() {
                    let PositionedLayoutItem::GlyphRun(run) = item else {
                        continue;
                    };
                    let nth = piece.entry(run.run().index()).or_insert(0);
                    let range = piece_range(run.run(), run.style_index(), *nth);
                    *nth += 1;
                    let span_id = run.style().brush.id;
                    let Some(span) = self.doc.get_node(span_id) else {
                        continue;
                    };
                    let Some(styles) = span.primary_styles() else {
                        continue;
                    };
                    let m = run.run().font_metrics();
                    let (ascent, descent) = (m.ascent.max(0.), m.descent.max(0.));
                    let top = oy + run.baseline() - ascent;
                    let rx = ox + run.offset();
                    if !pass {
                        // the root paints its own background as a box already
                        let color = background(&styles, opacity);
                        if span_id != node.id && color.a > 0. {
                            self.push(Item::Rect {
                                x: rx,
                                y: top,
                                w: run.advance(),
                                h: ascent + descent,
                                color,
                                radii: [0.; 4],
                            });
                        }
                        continue;
                    }
                    let text: String = tl
                        .text
                        .get(range)
                        .unwrap_or_default()
                        .chars()
                        .filter(|c| !matches!(c, '\u{FFFC}' | '\n' | '\r'))
                        .collect();
                    if text.trim().is_empty() {
                        continue;
                    }
                    let font = run.run().font();
                    let family = self.family(font.data.data(), font.data.id(), font.index);
                    let (underline, strike) = self.decoration(span, node.id);
                    let f = styles.get_font();
                    self.push(Item::Text(TextRun {
                        x: rx,
                        y: top,
                        w: run.advance(),
                        h: ascent + descent,
                        baseline: oy + run.baseline(),
                        text,
                        family,
                        size: run.run().font_size(),
                        weight: f.font_weight.value(),
                        italic: f.font_style != FontStyle::NORMAL,
                        color: rgba(&styles.clone_color(), opacity),
                        underline,
                        strike,
                    }));
                }
            }
        }
    }

    /// Underline and line-through of a span: its own or of an inline around it.
    fn decoration(&self, mut node: &'a Node, root: NodeId) -> (bool, bool) {
        let mut line = TextDecorationLine::empty();
        for _ in 0..64 {
            if let Some(s) = node.primary_styles() {
                line |= s.get_text().text_decoration_line;
            }
            if node.id == root {
                break;
            }
            match node.parent.and_then(|p| self.doc.get_node(p)) {
                Some(p) => node = p,
                None => break,
            }
        }
        (
            line.contains(TextDecorationLine::UNDERLINE),
            line.contains(TextDecorationLine::LINE_THROUGH),
        )
    }

    /// The family name inside a font file, read once per font.
    fn family(&mut self, data: &[u8], blob: u64, index: u32) -> Option<String> {
        if let Some(f) = self.fonts.get(&(blob, index)) {
            return f.clone();
        }
        use skrifa::MetadataProvider as _;
        use skrifa::string::StringId;
        let name = skrifa::FontRef::from_index(data, index).ok().and_then(|f| {
            [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
                .into_iter()
                .find_map(|id| {
                    f.localized_strings(id)
                        .english_or_first()
                        .map(|s| s.to_string())
                })
        });
        let name = name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty() && n.len() <= MAX_FAMILY);
        self.fonts.insert((blob, index), name.clone());
        name
    }

    /// Children in paint order: below-zero z-index, the normal ones, then the rest.
    fn children(&mut self, node: &Node, opacity: f32, depth: usize) {
        let mut order: Vec<NodeId> = Vec::new();
        if let Some(sc) = &node.stacking_context {
            order.extend(sc.neg_z_hoisted_children().map(|c| c.node_id));
        }
        if let Some(kids) = &*node.paint_children.borrow() {
            order.extend(kids.iter().copied());
        }
        if let Some(sc) = &node.stacking_context {
            order.extend(sc.pos_z_hoisted_children().map(|c| c.node_id));
        }
        for id in order {
            self.node(id, opacity, depth + 1);
        }
    }
}

/// The text of the `nth` glyph run of a shaped run: the clusters of one style next to
/// each other are one piece, in the order they are on screen.
fn piece_range<B: parley::Brush>(
    run: &parley::layout::Run<'_, B>,
    style: u16,
    nth: usize,
) -> std::ops::Range<usize> {
    let mut pieces: Vec<(u16, std::ops::Range<usize>)> = Vec::new();
    for c in run.clusters() {
        let r = c.text_range();
        match pieces.last_mut() {
            Some((s, p)) if *s == c.style_index() => {
                p.start = p.start.min(r.start);
                p.end = p.end.max(r.end);
            }
            _ => pieces.push((c.style_index(), r)),
        }
    }
    if run.is_rtl() {
        pieces.reverse();
    }
    match pieces.get(nth) {
        Some((s, r)) if *s == style => r.clone(),
        // order not like we think: all text of that style then
        _ => {
            let mut all = pieces.iter().filter(|(s, _)| *s == style).map(|(_, r)| r);
            let first = all.next().cloned().unwrap_or(0..0);
            all.fold(first, |a, r| a.start.min(r.start)..a.end.max(r.end))
        }
    }
}

/// The background colour of an element, with the opacity in it.
fn background(styles: &ComputedValues, opacity: f32) -> Rgba {
    let current = styles.clone_color();
    rgba(
        &styles
            .get_background()
            .background_color
            .resolve_to_absolute(&current),
        opacity,
    )
}

fn rgba(c: &AbsoluteColor, opacity: f32) -> Rgba {
    let [r, g, b, a] = *c.to_color_space(ColorSpace::Srgb).raw_components();
    let part = |v: f32| if v.is_finite() { v.clamp(0., 1.) } else { 0. };
    Rgba {
        r: part(r),
        g: part(g),
        b: part(b),
        a: part(a) * opacity,
    }
}

/// The corner radii in px, one value per corner (an ellipse becomes its smaller side),
/// cut so two corners never take more than the side.
fn radii(styles: &ComputedValues, w: f32, h: f32) -> [f32; 4] {
    let b = styles.get_border();
    let one = |r: &BorderCornerRadius| {
        let rx = r.0.width.0.resolve(CSSPixelLength::new(w)).px();
        let ry = r.0.height.0.resolve(CSSPixelLength::new(h)).px();
        let v = rx.min(ry);
        if v.is_finite() { v.max(0.) } else { 0. }
    };
    let r = [
        one(&b.border_top_left_radius),
        one(&b.border_top_right_radius),
        one(&b.border_bottom_right_radius),
        one(&b.border_bottom_left_radius),
    ];
    let sides = [r[0] + r[1], r[1] + r[2], r[2] + r[3], r[3] + r[0]];
    let room = [w, h, w, h];
    let f = sides
        .iter()
        .zip(room)
        .filter(|(s, _)| **s > 0.)
        .map(|(s, room)| (room / s).min(1.))
        .fold(1.0_f32, f32::min)
        .max(0.);
    r.map(|v| v * f)
}

/// Rgba pixels as png, None when the size does not fit the data.
fn rgba_png(data: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if w == 0 || h == 0 || data.len() != len {
        return None;
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.write_header().ok()?.write_image_data(data).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_table_makes_the_page_wider_not_cut() {
        let html = "<table style='width:1500px'><tr><td>far right</td></tr></table>";
        let page = layout(html, 600).unwrap();
        assert!(page.mail.width >= 1500, "width {}", page.mail.width);
        let narrow = layout("<p>short</p>", 600).unwrap();
        assert_eq!(narrow.mail.width, 600);
    }

    fn texts(page: &Page) -> Vec<&TextRun> {
        page.items
            .iter()
            .filter_map(|i| match i {
                Item::Text(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn simple_mail_gives_text_and_a_background() {
        let html = "<html><body style=\"margin:0\">\
            <div style=\"background:#ff0000;padding:10px;border-radius:4px\">\
            <span style=\"color:rgb(0,0,255);font-size:20px;font-weight:bold\">Hello</span> \
            <a href=\"https://example.com\" style=\"text-decoration:underline\">world</a>\
            </div></body></html>";
        let page = layout(html, 600).unwrap();
        assert_eq!(page.mail.width, 600);
        assert!(page.mail.png.is_empty());

        let red = page.items.iter().find_map(|i| match i {
            Item::Rect {
                color, radii, w, ..
            } if color.r > 0.99 && color.g < 0.01 => Some((*radii, *w)),
            _ => None,
        });
        let (radii, w) = red.expect("a red box");
        assert!((radii[0] - 4.).abs() < 0.01, "{radii:?}");
        assert!(w > 500., "the div takes the width: {w}");

        let runs = texts(&page);
        let hello = runs.iter().find(|t| t.text.contains("Hello")).unwrap();
        assert!((hello.size - 20.).abs() < 0.01);
        assert!(hello.weight >= 700.);
        assert!(hello.color.b > 0.99 && hello.color.r < 0.01);
        assert!(!hello.underline);
        let world = runs.iter().find(|t| t.text.contains("world")).unwrap();
        assert_eq!(world.text, "world");
        assert!(world.underline);
        assert!(world.x > hello.x);

        // the red box comes before the text in the paint order
        let at = |f: &dyn Fn(&Item) -> bool| page.items.iter().position(f).unwrap();
        let rect_at = at(&|i| matches!(i, Item::Rect { color, .. } if color.r > 0.99));
        let text_at = at(&|i| matches!(i, Item::Text(_)));
        assert!(rect_at < text_at);
        // links and lines for selection and find are there like with the picture
        assert!(
            page.mail
                .links
                .iter()
                .any(|l| l.url == "https://example.com")
        );
        assert!(page.mail.text.iter().any(|t| t.text.contains("Hello")));
    }

    #[test]
    fn borders_and_hidden_things() {
        let html = "<body style=\"margin:0\">\
            <p style=\"border:2px solid #00ff00;margin:0\">boxed</p>\
            <p style=\"display:none\">gone</p><p style=\"visibility:hidden\">hidden</p></body>";
        let page = layout(html, 400).unwrap();
        let border = page.items.iter().find_map(|i| match i {
            Item::Border { widths, colors, .. } => Some((*widths, *colors)),
            _ => None,
        });
        let (widths, colors) = border.expect("a border");
        assert_eq!(widths, [2.; 4]);
        assert!(
            colors
                .iter()
                .all(|c| c.g > 0.99 && c.r < 0.01 && c.a > 0.99)
        );
        let runs = texts(&page);
        assert!(runs.iter().any(|t| t.text == "boxed"));
        assert!(
            !runs
                .iter()
                .any(|t| t.text.contains("gone") || t.text.contains("hidden"))
        );
    }

    #[test]
    fn page_background_from_body() {
        let page = layout("<body style=\"background:#0000ff\">x</body>", 300).unwrap();
        match page.items.first() {
            Some(Item::Rect { x, y, w, color, .. }) => {
                assert_eq!((*x, *y, *w), (0., 0., 300.));
                assert!(color.b > 0.99);
            }
            other => panic!("no page background first: {other:?}"),
        }
    }

    #[test]
    fn inline_picture_is_kept_once() {
        // a 1x1 red png
        let png = rgba_png(&[255, 0, 0, 255], 1, 1).unwrap();
        let src = format!(
            "data:image/png;base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png)
        );
        let html = format!(
            "<body><img src=\"{src}\" width=20 height=10><img src=\"{src}\" width=5 height=5></body>"
        );
        let page = layout(&html, 300).unwrap();
        let images: Vec<_> = page
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Image { w, h, picture, .. } => Some((*w, *h, *picture)),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 2, "{:?}", page.items);
        assert_eq!((images[0].0, images[0].1), (20., 10.));
        assert!(page.pictures.len() <= 2 && !page.pictures.is_empty());
        assert_eq!(page.pictures[images[0].2].width, 1);
    }

    #[test]
    fn png_size_is_checked() {
        assert!(rgba_png(&[0; 4], 2, 2).is_none());
        assert!(rgba_png(&[], 0, 0).is_none());
        assert!(rgba_png(&[0; 16], 2, 2).is_some());
    }
}
