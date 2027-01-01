// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The size of the mail in the reading pane, like the slider at the bottom right of
//! outlook. The mail is laid out narrower or wider and then all its places are made
//! bigger or smaller, so it still wraps in the pane and links and selection stay right.

use lang::tr;
use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, IntoElement, ParentElement as _, Styled as _, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{Sizable as _, h_flex};
use htmldraw::Item;
use settings::{MAX_TEXT_ZOOM, MIN_TEXT_ZOOM};

use crate::mail_view::{Drawing, MAX_DRAW_WIDTH};
use crate::state::{Shell, View};
use crate::theme::Palette;

/// the buttons and one notch of the wheel
const STEP: u16 = 10;
/// the mail is drawn again when the slider rests this long
const REST: Duration = Duration::from_millis(150);
const SLIDER_W: f32 = 96.;

/// 100 is 1.0
pub(crate) fn factor(percent: u16) -> f32 {
    f32::from(percent.clamp(MIN_TEXT_ZOOM, MAX_TEXT_ZOOM)) / 100.
}

/// The css width to lay a mail out at, so it fills `pane` px after the zoom.
pub(crate) fn css_width(pane: u32, zoom: f32) -> u32 {
    ((pane as f32 / zoom).round() as u32).clamp(1, MAX_DRAW_WIDTH)
}

/// The next step up or down, always on a round ten.
fn stepped(now: u16, up: bool) -> u16 {
    let next = if up {
        (now / STEP + 1) * STEP
    } else {
        now.saturating_sub(1) / STEP * STEP
    };
    next.clamp(MIN_TEXT_ZOOM, MAX_TEXT_ZOOM)
}

/// All places and sizes of a drawn mail times `z`.
pub(crate) fn scaled(mut d: Drawing, z: f32) -> Drawing {
    if (z - 1.).abs() < 0.001 {
        return d;
    }
    let m = &mut d.mail;
    m.width = ((m.width as f32 * z).round() as u32).max(1);
    m.height = ((m.height as f32 * z).round() as u32).max(1);
    for l in &mut m.links {
        times([&mut l.x, &mut l.y, &mut l.w, &mut l.h], z);
    }
    for t in &mut m.text {
        times([&mut t.x, &mut t.y, &mut t.w, &mut t.h], z);
    }
    for b in &mut m.pictures {
        times([&mut b.x, &mut b.y, &mut b.w, &mut b.h], z);
    }
    if let Some(n) = &mut d.native {
        scale_items(&mut n.items, z);
    }
    d
}

pub(crate) fn scale_items(items: &mut [Item], z: f32) {
    for it in items {
        match it {
            Item::Rect { x, y, w, h, radii, .. } => {
                times([x, y, w, h], z);
                times(radii.each_mut(), z);
            }
            Item::Border { x, y, w, h, widths, radii, .. } => {
                times([x, y, w, h], z);
                times(widths.each_mut(), z);
                times(radii.each_mut(), z);
            }
            Item::Text(t) => {
                times([&mut t.x, &mut t.y, &mut t.w, &mut t.h], z);
                times([&mut t.baseline, &mut t.size], z);
            }
            Item::Image { x, y, w, h, .. } => times([x, y, w, h], z),
        }
    }
}

fn times<const N: usize>(v: [&mut f32; N], z: f32) {
    for x in v {
        *x *= z;
    }
}

/// The slider of the status bar, made with the window.
pub(crate) fn slider(percent: u16, cx: &mut Context<Shell>) -> Entity<SliderState> {
    let state = cx.new(|_| {
        SliderState::new()
            .min(f32::from(MIN_TEXT_ZOOM))
            .max(f32::from(MAX_TEXT_ZOOM))
            .step(f32::from(STEP))
            .default_value(f32::from(percent))
    });
    cx.subscribe(&state, |s: &mut Shell, _, ev: &SliderEvent, cx| {
        let SliderEvent::Change(v) = ev else { return };
        let v = v.end();
        if v.is_finite() {
            s.zoom_mail(v.round() as u16, cx);
        }
    })
    .detach();
    state
}

impl Shell {
    pub(crate) fn mail_zoom(&self) -> f32 {
        factor(self.settings.mail.text_zoom)
    }

    /// A new size of the mail text. The number moves at once, the mail is drawn and the
    /// setting saved when it rests: a pull of the slider gives a lot of them.
    fn zoom_mail(&mut self, percent: u16, cx: &mut Context<Self>) {
        let percent = percent.clamp(MIN_TEXT_ZOOM, MAX_TEXT_ZOOM);
        if percent == self.settings.mail.text_zoom {
            return;
        }
        self.settings.mail.text_zoom = percent;
        cx.notify();
        // a new one in its place drops the timer of the one before
        self.zoom_rest = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |s, cx| {
                // the value goes along: a settings.json changed outside is taken as
                // base first, and that one has the old zoom
                let zoom = s.settings.mail.text_zoom;
                s.update_settings(move |st| st.mail.text_zoom = zoom, cx);
                s.redraw_zoomed(cx);
            });
        }));
    }

    /// From a button, a key or the wheel: the slider goes along.
    pub(crate) fn set_mail_zoom(&mut self, percent: u16, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let percent = percent.clamp(MIN_TEXT_ZOOM, MAX_TEXT_ZOOM);
        self.zoom_slider
            .update(cx, |s, cx| s.set_value(f32::from(percent), window, cx));
        self.zoom_mail(percent, cx);
    }

    pub(crate) fn step_mail_zoom(&mut self, up: bool, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.set_mail_zoom(stepped(self.settings.mail.text_zoom, up), window, cx);
    }

    /// "- slider + 100%" at the right of the status bar, only where a mail is read.
    pub(crate) fn zoom_control(&self, p: &Palette, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.view != View::Mail || self.settings.mail.reading_pane == settings::ReadingPane::Off {
            return None;
        }
        let now = self.settings.mail.text_zoom;
        let step = |id: &'static str, icon: IconName, tip: &'static str, up: bool, cx: &mut Context<Self>| {
            Button::new(id)
                .icon(icon)
                .xsmall()
                .ghost()
                .text_color(p.muted)
                .tooltip(tip)
                .on_click(cx.listener(move |s, _, window, cx| s.step_mail_zoom(up, window, cx)))
        };
        Some(
            h_flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(step("zoom-out", IconName::Minus, tr!("Smaller mail text"), false, cx))
                .child(div().w(crate::theme::spx(SLIDER_W)).px_1().child(Slider::new(&self.zoom_slider)))
                .child(step("zoom-in", IconName::Plus, tr!("Bigger mail text (Ctrl and the mouse wheel over the mail works too)"), true, cx))
                .child(
                    // a fixed width, else the bar moves with every number
                    div().w(crate::theme::spx(48.)).child(
                        Button::new("zoom-reset")
                            .label(format!("{now}%"))
                            .xsmall()
                            .ghost()
                            .text_color(p.muted)
                            .tooltip(tr!("Back to 100%"))
                            .on_click(cx.listener(|s, _, window, cx| s.set_mail_zoom(100, window, cx))),
                    ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_go_to_round_numbers_and_stop() {
        assert_eq!(stepped(100, true), 110);
        assert_eq!(stepped(100, false), 90);
        assert_eq!(stepped(93, true), 100);
        assert_eq!(stepped(93, false), 90);
        assert_eq!(stepped(MAX_TEXT_ZOOM, true), MAX_TEXT_ZOOM);
        assert_eq!(stepped(MIN_TEXT_ZOOM, false), MIN_TEXT_ZOOM);
    }

    #[test]
    fn the_mail_fills_the_pane_after_the_zoom() {
        assert_eq!(css_width(800, 1.), 800);
        assert_eq!(css_width(800, 2.), 400);
        assert_eq!(css_width(800, 0.5), 1600);
        assert_eq!(css_width(2880, 0.5), MAX_DRAW_WIDTH);
        assert_eq!(factor(0), factor(MIN_TEXT_ZOOM));
    }

    #[test]
    fn links_and_text_grow_together() {
        let page = htmldraw::layout("<p>hello <a href='https://example.com'>link</a></p>", 400).unwrap();
        let d = Drawing {
            mail: page.mail,
            native: Some(crate::mail_view::Native { items: page.items, pictures: Vec::new() }),
            page: None,
        };
        let (w, link, text) = (d.mail.width, d.mail.links[0].clone(), d.mail.text[0].clone());
        let big = scaled(d, 2.);
        assert_eq!(big.mail.width, w * 2);
        assert_eq!(big.mail.links[0].x, link.x * 2.);
        assert_eq!(big.mail.text[0].h, text.h * 2.);
    }
}
