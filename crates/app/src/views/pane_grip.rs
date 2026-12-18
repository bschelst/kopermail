// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pane sizes the user drags: kept in the settings so they come back after a restart.
//! The split panes (folders, list) use the resizable group of the kit, the side panels
//! (AI, calendar) get a grip band on their edge from here.

use std::time::Duration;

use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, Pixels,
    StatefulInteractiveElement as _, Styled as _, Task, div, prelude::FluentBuilder as _, px,
};
use settings::Pane;

use crate::state::Shell;
use crate::theme::Palette;

/// wait this long after the last change before the file is written
const SAVE_AFTER: Duration = Duration::from_millis(600);
/// how wide the grip band on the edge of a side panel is
const GRIP_W: f32 = 5.;

#[derive(Default)]
pub(crate) struct PaneUi {
    /// the side panel being dragged now
    drag: Option<Drag>,
    /// the save that waits, a newer change drops it
    save: Option<Task<()>>,
}

#[derive(Clone, Copy)]
struct Drag {
    pane: Pane,
    start_x: f32,
    start_w: f32,
    /// +1 when the grip is on the right edge, -1 on the left edge
    sign: f32,
}

/// the new width of a dragged side panel, kept in its range
fn dragged_width(d: Drag, x: f32) -> f32 {
    d.pane.clamp(d.start_w + d.sign * (x - d.start_x))
}

impl Shell {
    /// the size to use for a pane, the saved one or its default
    pub(crate) fn pane_size(&self, pane: Pane) -> Pixels {
        px(self.settings.panes.get(pane))
    }

    /// a new size for a pane, written to the file a bit later (not on every frame)
    pub(crate) fn set_pane_size(&mut self, pane: Pane, v: f32, cx: &mut Context<Self>) {
        let next = self.settings.panes.with(pane, v);
        if next == self.settings.panes {
            return;
        }
        self.settings.panes = next;
        self.save_panes_later(cx);
    }

    fn save_panes_later(&mut self, cx: &mut Context<Self>) {
        // the old task is dropped here, that cancels it
        self.pane_ui.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |s, cx| {
                s.pane_ui.save = None;
                // the sizes go along, a settings.json changed outside has the old ones
                let panes = s.settings.panes;
                s.update_settings(move |st| st.panes = panes, cx);
            });
        }));
    }

    /// The band on the edge of a side panel that drags its width. The panel must be
    /// `relative()`. `left`: the band sits on the left edge (a panel at the right).
    pub(crate) fn pane_grip(
        &self,
        pane: Pane,
        left: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let line = p.accent;
        let active = self.pane_ui.drag.is_some_and(|d| d.pane == pane);
        div()
            .id(("pane-grip", pane as usize))
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(GRIP_W))
            .when(left, |d| d.left_0())
            .when(!left, |d| d.right_0())
            .cursor_col_resize()
            .when(active, |d| d.bg(line))
            .hover(move |s| s.bg(line.opacity(0.6)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.pane_ui.drag = Some(Drag {
                        pane,
                        start_x: f32::from(ev.position.x),
                        start_w: this.settings.panes.get(pane),
                        sign: if left { -1. } else { 1. },
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
    }

    /// While a side panel is dragged: the moves and the release over the whole window,
    /// so the drag goes on when the mouse leaves the band.
    pub(crate) fn pane_drag_layer(&self, cx: &mut Context<Self>) -> gpui::Canvas<()> {
        let this = cx.entity().downgrade();
        let drag = self.pane_ui.drag;
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let Some(d) = drag else {
                    return;
                };
                let t = this.clone();
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let w = dragged_width(d, f32::from(ev.position.x));
                        let _ = t.update(cx, |s, cx| {
                            s.settings.panes = s.settings.panes.with(d.pane, w);
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = this.update(cx, |s, cx| {
                            s.pane_ui.drag = None;
                            s.save_panes_later(cx);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// after a drag of a split (folders, list): the first panel size to the settings
    pub(crate) fn split_resized(
        &mut self,
        pane: Pane,
        sizes: &[Pixels],
        cx: &mut Context<Self>,
    ) {
        if let Some(first) = sizes.first() {
            let v = f32::from(*first);
            if v > 0. {
                self.set_pane_size(pane, v, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_on_the_left_edge_grows_to_the_left() {
        let d = Drag {
            pane: Pane::AiSide,
            start_x: 1000.,
            start_w: 340.,
            sign: -1.,
        };
        assert_eq!(dragged_width(d, 900.), 440.);
        // never past the range
        assert_eq!(dragged_width(d, 0.), 640.);
        assert_eq!(dragged_width(d, 5000.), 260.);
    }

    #[test]
    fn drag_on_the_right_edge_grows_to_the_right() {
        let d = Drag {
            pane: Pane::CalSide,
            start_x: 240.,
            start_w: 240.,
            sign: 1.,
        };
        assert_eq!(dragged_width(d, 300.), 300.);
    }
}
