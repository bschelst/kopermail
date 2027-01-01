// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the viewer draws: the dark backdrop, a bar with the tools on top, the
//! picture in the middle, arrows for the other pictures of the mail.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement as _, Render, ScrollWheelEvent,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div,
    px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::{PictureViewer, math};
use crate::theme::Palette;

/// px of a wheel "line" on a touchpad that gives pixels
const PX_PER_NOTCH: f32 = 50.;
/// the dark edge around the panel and the height of its bar
const PAD: f32 = 28.;
const BAR_H: f32 = 48.;

/// the picture area in the window: inside the edge, the border and under the bar
fn stage_bounds(window: gpui::Size<gpui::Pixels>) -> gpui::Bounds<gpui::Pixels> {
    let (w, h) = (f32::from(window.width), f32::from(window.height));
    let left = PAD + 1.;
    let top = PAD + 1. + BAR_H;
    gpui::Bounds::new(
        gpui::point(px(left), px(top)),
        gpui::size(px((w - 2. * left).max(1.)), px((h - top - PAD - 1.).max(1.))),
    )
}

impl PictureViewer {
    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            // ctrl+c copies, the rest goes on
            if k.modifiers.secondary() && k.key == "c" {
                self.copy(cx);
                cx.stop_propagation();
            }
            return;
        }
        match k.key.as_str() {
            "escape" => self.close(window, cx),
            "+" | "=" | "kp_add" => self.zoom_in(cx),
            "-" | "kp_subtract" => self.zoom_out(cx),
            "0" => self.fit(cx),
            "r" if k.modifiers.shift => self.rotate(false, cx),
            "r" => self.rotate(true, cx),
            "left" => self.step(-1, cx),
            "right" => self.step(1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_wheel(&mut self, ev: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let up = match ev.delta {
            // a mouse wheel notch comes as a few lines, one step per notch
            gpui::ScrollDelta::Lines(d) => d.y.clamp(-1., 1.),
            gpui::ScrollDelta::Pixels(d) => f32::from(d.y) / PX_PER_NOTCH,
        };
        let b = self.view.get();
        let c = b.center();
        let at = (
            f32::from(ev.position.x - c.x),
            f32::from(ev.position.y - c.y),
        );
        let z = math::wheel_zoom(self.zoom_now(), up);
        self.set_zoom(z, Some(at), cx);
        cx.stop_propagation();
    }

    fn on_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        // a double click goes between fit and 100% at the mouse
        if ev.click_count == 2 {
            if self.zoom.is_none() {
                let c = self.view.get().center();
                let at = (f32::from(ev.position.x - c.x), f32::from(ev.position.y - c.y));
                self.set_zoom(1.0, Some(at), cx);
            } else {
                self.fit(cx);
            }
            return;
        }
        self.drag = Some((ev.position, self.pan));
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((start, pan)) = self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        // a drag of a fitted picture fixes the zoom first
        if self.zoom.is_none() {
            self.zoom = Some(self.zoom_now());
        }
        self.pan = (
            pan.0 + f32::from(ev.position.x - start.x),
            pan.1 + f32::from(ev.position.y - start.y),
        );
        self.keep_in_view();
        cx.notify();
    }

    fn tool(
        &self,
        id: &'static str,
        icon: IconName,
        tip: &'static str,
        cx: &mut Context<Self>,
        f: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Button {
        Button::new(id)
            .icon(icon)
            .small()
            .ghost()
            .tooltip(tip)
            .on_click(cx.listener(move |v, _, window, cx| f(v, window, cx)))
    }

    fn bar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.pics.len();
        let count = (n > 1).then(|| tr!("{at} of {n}", at = self.ix + 1, n = n));
        let size = self
            .shown
            .as_ref()
            .map(|s| format!("{} x {}", s.orig.0, s.orig.1));
        let sep = || div().w(px(1.)).h(px(20.)).mx_1().bg(p.border);
        h_flex()
            .flex_none()
            .h(px(BAR_H))
            .px_3()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(self.name().to_owned())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .truncate()
                            .child(SharedString::from(
                                [count, size].into_iter().flatten().collect::<Vec<_>>().join("  ·  "),
                            )),
                    ),
            )
            .child(self.tool("pv-out", IconName::ZoomOut, tr!("Zoom out (-)"), cx, |v, _, cx| v.zoom_out(cx)))
            .child(
                div()
                    .w(px(52.))
                    .text_sm()
                    .text_center()
                    .child(SharedString::from(math::percent(self.zoom_now()))),
            )
            .child(self.tool("pv-in", IconName::ZoomIn, tr!("Zoom in (+)"), cx, |v, _, cx| v.zoom_in(cx)))
            .child(
                Button::new("pv-fit")
                    .label(tr!("Fit"))
                    .small()
                    .when(self.zoom.is_none(), |b| b.outline())
                    .when(self.zoom.is_some(), |b| b.ghost())
                    .tooltip(tr!("Fit in the window (0)"))
                    .on_click(cx.listener(|v, _, _, cx| v.fit(cx))),
            )
            .child(
                Button::new("pv-100")
                    .label("100%")
                    .small()
                    .ghost()
                    .tooltip(tr!("Real size"))
                    .on_click(cx.listener(|v, _, _, cx| v.actual(cx))),
            )
            .child(sep())
            .child(self.tool("pv-left", IconName::RotateCcw, tr!("Rotate left (Shift+R)"), cx, |v, _, cx| {
                v.rotate(false, cx)
            }))
            .child(self.tool("pv-right", IconName::RotateCw, tr!("Rotate right (R)"), cx, |v, _, cx| {
                v.rotate(true, cx)
            }))
            .child(sep())
            .child(
                Button::new("pv-save")
                    .icon(IconName::Download)
                    .label(tr!("Save as..."))
                    .small()
                    .ghost()
                    .on_click(cx.listener(|v, _, _, cx| v.save_as(cx))),
            )
            .child(
                Button::new("pv-copy")
                    .icon(IconName::Copy)
                    .label(tr!("Copy"))
                    .small()
                    .ghost()
                    .on_click(cx.listener(|v, _, _, cx| v.copy(cx))),
            )
            .child(sep())
            .child(self.tool("pv-close", IconName::X, tr!("Close (Esc)"), cx, |v, w, cx| v.close(w, cx)))
    }

    /// the picture at its zoom and pan, or what is going on
    fn stage(&self, p: &Palette) -> gpui::AnyElement {
        let tex = self.shown.as_ref().and_then(|s| s.tex.as_ref());
        let (Some((_, tex)), Some(size)) = (tex, self.size()) else {
            let msg = self.error.clone().unwrap_or_else(|| tr!("Loading the picture...").into());
            let colour = if self.error.is_some() { p.danger } else { p.muted };
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(colour)
                .child(SharedString::from(msg))
                .into_any_element();
        };
        let z = self.zoom_now();
        let (vw, vh) = self.view_size();
        let (w, h) = (size.0 * z, size.1 * z);
        let pan = math::clamp_pan(self.pan, (w, h), (vw, vh));
        gpui::img(tex.clone())
            .absolute()
            .left(px(vw / 2. + pan.0 - w / 2.))
            .top(px(vh / 2. + pan.1 - h / 2.))
            .w(px(w))
            .h(px(h))
            .object_fit(ObjectFit::Fill)
            .into_any_element()
    }

    fn arrow(&self, left: bool, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let b = Button::new(if left { "pv-prev" } else { "pv-next" })
            .icon(if left { IconName::ChevronLeft } else { IconName::ChevronRight })
            .large()
            .outline()
            .tooltip(if left { tr!("Previous picture (Left)") } else { tr!("Next picture (Right)") })
            .on_click(cx.listener(move |v, _, _, cx| v.step(if left { -1 } else { 1 }, cx)));
        div()
            .absolute()
            .top(gpui::relative(0.5))
            .mt(px(-20.))
            .when(left, |d| d.left(px(12.)))
            .when(!left, |d| d.right(px(12.)))
            .bg(p.surface)
            .child(b)
    }
}

impl Render for PictureViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.give_back(window);
        let p = crate::theme::palette(cx);
        // the layer fills the window, so where the picture area is follows from the
        // window size (a measure while painting came one frame late, the fit with it)
        self.view.set(stage_bounds(window.viewport_size()));
        let many = self.pics.len() > 1;
        let grabbing = self.drag.is_some();
        let stage = div()
            .id("pv-stage")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(p.bg)
            .cursor(if grabbing {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            })
            .child(self.stage(&p))
            .on_scroll_wheel(cx.listener(|v, ev, _, cx| v.on_wheel(ev, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|v, ev, _, cx| v.on_down(ev, cx)))
            .on_mouse_move(cx.listener(|v, ev, _, cx| v.on_move(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.drag = None;
                    cx.notify();
                }),
            )
            .when(many, |d| d.child(self.arrow(true, &p, cx)).child(self.arrow(false, &p, cx)));
        let panel = v_flex()
            .id("pv-panel")
            .size_full()
            .bg(p.surface)
            .text_color(p.text)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(self.bar(&p, cx))
            .child(stage);
        div()
            .id("pv-layer")
            .key_context("PictureViewer")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, ev, window, cx| v.on_key(ev, window, cx)))
            .on_any_mouse_down(cx.listener(|v, _, window, cx| window.focus(&v.focus, cx)))
            .absolute()
            .inset_0()
            // the top bar free, same as the document viewer and the settings
            .top(crate::theme::spx(crate::views::shell::TOP_BAR_H))
            .p(px(PAD))
            .bg(gpui::hsla(0., 0., 0., 0.6))
            .occlude()
            .on_click(cx.listener(|v, _, window, cx| v.close(window, cx)))
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_area_is_inside_the_panel() {
        let b = stage_bounds(gpui::size(px(1000.), px(800.)));
        assert_eq!(f32::from(b.origin.x), PAD + 1.);
        assert_eq!(f32::from(b.origin.y), PAD + 1. + BAR_H);
        assert_eq!(f32::from(b.size.width), 1000. - 2. * (PAD + 1.));
        assert_eq!(f32::from(b.size.height), 800. - (PAD + 1. + BAR_H) - PAD - 1.);
        // a tiny window gives no negative size
        let t = stage_bounds(gpui::size(px(10.), px(10.)));
        assert!(f32::from(t.size.width) >= 1. && f32::from(t.size.height) >= 1.);
    }
}
