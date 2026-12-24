// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pane sizes the user drags: kept in the settings so they come back after a restart.
//! The split panes (folders, list) use the resizable group of the kit, the side panels
//! (AI, calendar) and the conversation under a mail get a grip band on their edge here.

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
    thread_drag: Option<ThreadDrag>,
    /// the save that waits, a newer change drops it
    save: Option<Task<()>>,
    /// the scroll of the conversation under the mail, it knows its real height too
    pub(crate) thread_scroll: gpui::ScrollHandle,
    /// frames that still have to scroll it to the open mail
    pub(crate) thread_show: std::cell::Cell<u8>,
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

/// a drag of the top edge of the conversation, up is bigger
#[derive(Clone, Copy)]
struct ThreadDrag {
    start_y: f32,
    /// the height on screen when it began, a short conversation is lower than the saved one
    start_h: f32,
    /// the most it can be now: all its mails in view, or the half of a low window
    most: f32,
    saved: f32,
}

/// The new height. Past the most there is nothing to gain: a bigger saved height stays
/// then, a short conversation or a low window must not make the others small.
fn dragged_height(d: ThreadDrag, y: f32) -> f32 {
    let h = d.start_h + d.start_y - y;
    Pane::Thread.clamp(if h >= d.most { d.saved.max(d.most) } else { h })
}

/// What the mail above the conversation needs: its title, the header and some lines of text.
const MAIL_ROOM: f32 = 260.;

/// The most the conversation takes of the pane: the saved height, and in a low window
/// not more then half, and the mail keeps room for its header and some lines. `pane` is 0
/// before the first frame.
pub(crate) fn thread_cap(saved: f32, pane: f32) -> f32 {
    if pane <= 0. {
        return saved;
    }
    let room = (pane / 2.).min(pane - MAIL_ROOM);
    saved.min(room.max(Pane::Thread.range().1))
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

    /// The band on the top edge of the conversation under the mail, drags its height.
    pub(crate) fn thread_grip(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let line = p.accent;
        div()
            .id("thread-grip")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(GRIP_W))
            .cursor_row_resize()
            .when(self.pane_ui.thread_drag.is_some(), |d| d.bg(line))
            .hover(move |s| s.bg(line.opacity(0.6)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let scroll = &this.pane_ui.thread_scroll;
                    let shown = f32::from(scroll.bounds().size.height);
                    let content = shown + f32::from(scroll.max_offset().y);
                    let pane = shown + f32::from(this.find.scroll.bounds().size.height);
                    this.pane_ui.thread_drag = Some(ThreadDrag {
                        start_y: f32::from(ev.position.y),
                        start_h: shown,
                        most: thread_cap(content, pane),
                        saved: this.settings.panes.get(Pane::Thread),
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
    }

    fn drag_to(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let (pane, v) = if let Some(d) = self.pane_ui.thread_drag {
            (Pane::Thread, dragged_height(d, f32::from(at.y)))
        } else if let Some(d) = self.pane_ui.drag {
            (d.pane, dragged_width(d, f32::from(at.x)))
        } else {
            return;
        };
        self.settings.panes = self.settings.panes.with(pane, v);
        cx.notify();
    }

    /// While a side panel is dragged: the moves and the release over the whole window,
    /// so the drag goes on when the mouse leaves the band.
    pub(crate) fn pane_drag_layer(&self, cx: &mut Context<Self>) -> gpui::Canvas<()> {
        let this = cx.entity().downgrade();
        let dragging = self.pane_ui.drag.is_some() || self.pane_ui.thread_drag.is_some();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if !dragging {
                    return;
                }
                let t = this.clone();
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let _ = t.update(cx, |s, cx| s.drag_to(ev.position, cx));
                    }
                });
                window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = this.update(cx, |s, cx| {
                            s.pane_ui.drag = None;
                            s.pane_ui.thread_drag = None;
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
    fn the_conversation_grows_upwards_to_its_last_mail() {
        let d = ThreadDrag { start_y: 700., start_h: 120., most: 300., saved: 120. };
        assert_eq!(dragged_height(d, 650.), 170.);
        assert_eq!(dragged_height(d, 740.), 80.);
        // not smaller than its minimum, not bigger than all its mails
        assert_eq!(dragged_height(d, 900.), 60.);
        assert_eq!(dragged_height(d, 100.), 300.);
        // two mails with a big saved height: pulling it up keeps that one
        let short = ThreadDrag { start_h: 95., most: 95., saved: 260., ..d };
        assert_eq!(dragged_height(short, 600.), 260.);
        assert_eq!(dragged_height(short, 710.), 85.);
        // a low window shows 250 of the saved 400: a small pull up keeps the 400
        let low = ThreadDrag { start_h: 250., most: 250., saved: 400., ..d };
        assert_eq!(dragged_height(low, 690.), 400.);
    }

    #[test]
    fn a_low_window_keeps_room_for_the_mail() {
        assert_eq!(thread_cap(400., 0.), 400.);
        assert_eq!(thread_cap(400., 1000.), 400.);
        assert_eq!(thread_cap(400., 600.), 300.);
        // the reading pane under the list is low, there the mail goes first
        assert_eq!(thread_cap(140., 340.), 80.);
        assert_eq!(thread_cap(400., 50.), 60.);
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
