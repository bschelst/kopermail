// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The pens of the Draw tab: each pen in its own colour on the button, the chosen one
//! pressed, and an arrow with colour and thickness for each pen, like outlook.

use lang::{tk, tr};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, Selectable as _, Sizable as _, h_flex, v_flex};

use super::ComposeView;
use super::color_pick::swatch;
use super::draw::Tool;

/// see-through like a marker
const MARKER_ALPHA: u8 = 110;

const PEN_COLORS: &[(&str, u32)] = &[
    (tk!("Black"), 0x141414),
    (tk!("Red"), 0xd21e1e),
    (tk!("Blue"), 0x0f6cbd),
    (tk!("Green"), 0x107c10),
    (tk!("Orange"), 0xca5010),
    (tk!("Purple"), 0x5c2e91),
];
const MARKER_COLORS: &[(&str, u32)] = &[
    (tk!("Yellow"), 0xffe600),
    (tk!("Green"), 0x3cdc3c),
    (tk!("Pink"), 0xff5ac8),
    (tk!("Turquoise"), 0x32d2f0),
];
const PEN_WIDTHS: &[(&str, f32)] = &[(tk!("Thin"), 2.), (tk!("Medium"), 3.), (tk!("Thick"), 6.)];
const MARKER_WIDTHS: &[(&str, f32)] = &[(tk!("Thin"), 10.), (tk!("Medium"), 16.), (tk!("Thick"), 24.)];

/// colour and width of the black pen, the red pen and the highlighter
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pens([([u8; 4], f32); 3]);

impl Default for Pens {
    fn default() -> Self {
        Self([Tool::Black.ink(), Tool::Red.ink(), Tool::Highlighter.ink()])
    }
}

fn slot(t: Tool) -> Option<usize> {
    match t {
        Tool::Black => Some(0),
        Tool::Red => Some(1),
        Tool::Highlighter => Some(2),
        Tool::Eraser => None,
    }
}

fn to_rgba(rgb: u32, marker: bool) -> [u8; 4] {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b, if marker { MARKER_ALPHA } else { 255 }]
}

fn rgb_of(rgba: [u8; 4]) -> u32 {
    u32::from_be_bytes([0, rgba[0], rgba[1], rgba[2]])
}

impl Pens {
    pub(crate) fn ink(&self, t: Tool) -> ([u8; 4], f32) {
        slot(t).map_or_else(|| t.ink(), |i| self.0[i])
    }

    /// a new colour (rgb), the width stays
    pub(crate) fn with_color(self, t: Tool, rgb: u32) -> Self {
        let mut out = self;
        if let Some(i) = slot(t) {
            out.0[i].0 = to_rgba(rgb, t == Tool::Highlighter);
        }
        out
    }

    pub(crate) fn with_width(self, t: Tool, w: f32) -> Self {
        let mut out = self;
        if let Some(i) = slot(t) {
            out.0[i].1 = w.clamp(1., 40.);
        }
        out
    }

    /// the colour of a pen as the button shows it (no see-through)
    fn shown(&self, t: Tool) -> gpui::Hsla {
        gpui::rgb(rgb_of(self.ink(t).0)).into()
    }
}

impl ComposeView {
    fn pen_set(&mut self, t: Tool, color: Option<u32>, width: Option<f32>, cx: &mut Context<Self>) {
        let mut p = self.draw.pens;
        if let Some(c) = color {
            p = p.with_color(t, c);
        }
        if let Some(w) = width {
            p = p.with_width(t, w);
        }
        self.draw.pens = p;
        self.draw_tool(t, cx);
    }

    /// One pen: the button in the pen colour (pressed when it is the one in use) and
    /// its arrow with colours and thickness.
    pub(super) fn pen_button(&self, id: &'static str, label: &'static str, t: Tool, cx: &mut Context<Self>) -> AnyElement {
        let on = self.draw.open && self.draw.tool == t;
        let color = self.draw.pens.shown(t);
        let icon = if t == Tool::Highlighter { IconName::Highlighter } else { IconName::Pencil };
        let big = crate::ribbon::is_big();
        let pal = crate::theme::palette(cx);
        // a black pen on a dark ribbon: the icon in the text colour, the bar keeps the ink
        let icon_color = if (color.l - pal.bg.l).abs() < 0.25 { pal.text } else { color };
        let face = v_flex()
            .items_center()
            .gap(px(1.))
            .child(Icon::new(icon).size(px(if big { 22. } else { 14. })).text_color(icon_color))
            .child(
                div()
                    .w(px(if big { 22. } else { 16. }))
                    .h(px(4.))
                    .rounded_sm()
                    .border_1()
                    .border_color(pal.muted.opacity(0.6))
                    .bg(color),
            );
        let main = Button::new(id)
            .small()
            .ghost()
            .selected(on)
            .when_on(on)
            .tooltip(tr!("{label}: draw on the canvas", label = label))
            .child(if big {
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(face)
                    .child(div().text_xs().whitespace_nowrap().child(label))
            } else if crate::ribbon::is_compact() {
                v_flex().child(face)
            } else {
                h_flex().gap_1().items_center().child(face).child(div().text_sm().child(label))
            })
            .on_click(cx.listener(move |v, _, _, cx| v.draw_tool(t, cx)));
        let main = if big { main.h(px(64.)).px_2() } else { main };
        let marker = t == Tool::Highlighter;
        let (colors, widths) = if marker { (MARKER_COLORS, MARKER_WIDTHS) } else { (PEN_COLORS, PEN_WIDTHS) };
        let (now_rgb, now_w) = {
            let (c, w) = self.draw.pens.ink(t);
            (rgb_of(c), w)
        };
        let view = cx.entity().downgrade();
        let line_color = pal.text;
        let arrow = Button::new((id, 1usize))
            .small()
            .ghost()
            .w(px(16.))
            .when(big, |b| b.h(px(64.)))
            .tooltip(tr!("{label}: colour and thickness", label = label))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.label(tr!("Color"));
                for (name, c) in colors.iter().copied() {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            h_flex().gap_2().items_center().child(swatch(gpui::rgb(c).into(), 14.)).child(lang::text(name))
                        })
                        .checked(c == now_rgb)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |v, cx| v.pen_set(t, Some(c), None, cx));
                        }),
                    );
                }
                menu = menu.separator().label(tr!("Thickness"));
                for (name, w) in widths.iter().copied() {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().w(px(18.)).h(px((w / 2.).clamp(1., 8.))).rounded_sm().bg(line_color))
                                .child(lang::text(name))
                        })
                        .checked((w - now_w).abs() < 0.1)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |v, cx| v.pen_set(t, None, Some(w), cx));
                        }),
                    );
                }
                menu
            });
        h_flex().flex_none().child(main).child(arrow).into_any_element()
    }
}

/// a pressed tool gets the outline too, the light fill alone is hard to see in dark
trait WhenOn {
    fn when_on(self, on: bool) -> Self;
}

impl WhenOn for Button {
    fn when_on(self, on: bool) -> Self {
        if on { self.outline() } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pens_keep_their_own_colour_and_width() {
        let p = Pens::default();
        assert_eq!(p.ink(Tool::Black), Tool::Black.ink());
        let p = p.with_color(Tool::Red, 0x0f6cbd).with_width(Tool::Red, 6.);
        assert_eq!(p.ink(Tool::Red), ([0x0f, 0x6c, 0xbd, 255], 6.));
        // the black pen did not change
        assert_eq!(p.ink(Tool::Black), Tool::Black.ink());
        // the marker stays see-through, a silly width is held in
        let m = p.with_color(Tool::Highlighter, 0xff5ac8).with_width(Tool::Highlighter, 500.);
        assert_eq!(m.ink(Tool::Highlighter), ([0xff, 0x5a, 0xc8, MARKER_ALPHA], 40.));
        // the eraser has no ink to set
        assert_eq!(m.with_color(Tool::Eraser, 1), m);
    }

    #[test]
    fn rgb_round_trip() {
        assert_eq!(rgb_of(to_rgba(0x123456, false)), 0x123456);
    }
}
