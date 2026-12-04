// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Scroll along while a text selection is dragged above or below the view, like every
//! app does: the further out the mouse, the faster. Used by the reading pane and the
//! mail window. The mouse is followed on window level, so moves outside the mail
//! still count.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollHandle, Styled as _, WeakEntity, Window, px,
};

use crate::state::Shell;

/// px per frame at the edge and at most
const MIN_STEP: f32 = 4.;
const MAX_STEP: f32 = 40.;
/// extra px per frame for each px the mouse is out
const PER_PX: f32 = 0.4;
/// about one frame
const TICK: Duration = Duration::from_millis(16);

/// How far to scroll this frame for a mouse at `y` and a view from `top` to `bottom`:
/// below 0 up, above 0 down, 0 while the mouse is inside.
pub(crate) fn step(y: f32, top: f32, bottom: f32) -> f32 {
    if y < top {
        -(MIN_STEP + (top - y) * PER_PX).min(MAX_STEP)
    } else if y > bottom {
        (MIN_STEP + (y - bottom) * PER_PX).min(MAX_STEP)
    } else {
        0.
    }
}

/// Scroll by `dy` (down is plus), kept inside the content. Gives how far the content
/// really went up (minus: down).
fn scroll_by(s: &ScrollHandle, dy: f32) -> f32 {
    let off = s.offset();
    let max = s.max_offset().y.max(px(0.));
    let new = (off.y - px(dy)).max(-max).min(px(0.));
    s.set_offset(gpui::point(off.x, new));
    f32::from(off.y - new)
}

fn outside(s: &ScrollHandle, at: Point<Pixels>) -> bool {
    let b = s.bounds();
    b.size.height > px(0.) && step(f32::from(at.y), f32::from(b.top()), f32::from(b.bottom())) != 0.
}

/// The mouse while a drag goes on, and whether the scroll loop runs.
#[derive(Default, Clone)]
pub(crate) struct AutoScroll {
    pointer: Rc<Cell<Option<Point<Pixels>>>>,
    running: Rc<Cell<bool>>,
    /// where the last selection started, in content px (window less the scroll)
    anchor: Rc<Cell<Option<Point<Pixels>>>>,
}

/// What a view does when the drag goes on outside its mail.
pub(crate) trait DragView: 'static + Sized {
    /// a selection drag is going on now
    fn dragging(&self) -> bool;
    fn auto(&self) -> AutoScroll;
    fn scroll(&self) -> ScrollHandle;
    /// the selection end follows the mouse; `moved` is how far the content went up,
    /// the start of the selection moves with it
    fn drag_to(&mut self, at: Point<Pixels>, moved: f32, cx: &mut Context<Self>);
    /// the button came up outside the mail
    fn drag_end(&mut self, cx: &mut Context<Self>);
}

impl AutoScroll {
    /// A press on the mail: the start of the selection. With shift and an earlier
    /// start that one stays, so the click extends the selection.
    pub(crate) fn press(&self, s: &ScrollHandle, at: Point<Pixels>, shift: bool) -> Point<Pixels> {
        let off = s.offset();
        match self.anchor.get() {
            Some(a) if shift => a + off,
            _ => {
                self.anchor.set(Some(at - off));
                at
            }
        }
    }

    /// Start the loop when the mouse is out and it does not run yet.
    fn kick<V: DragView>(&self, view: WeakEntity<V>, s: ScrollHandle, cx: &mut App) {
        let Some(at) = self.pointer.get() else {
            return;
        };
        if self.running.get() || !outside(&s, at) {
            return;
        }
        self.running.set(true);
        let (ptr, run) = (self.pointer.clone(), self.running.clone());
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let Some(at) = ptr.get() else { break };
                let b = s.bounds();
                let dy = step(f32::from(at.y), f32::from(b.top()), f32::from(b.bottom()));
                if dy == 0. {
                    break;
                }
                let moved = scroll_by(&s, dy);
                let alive = view.update(cx, |v, cx| {
                    if v.dragging() {
                        v.drag_to(at, moved, cx);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                });
                // the end of the mail: nothing more to scroll, the loop stops
                if !alive.unwrap_or(false) || moved == 0. {
                    break;
                }
            }
            run.set(false);
        })
        .detach();
    }
}

/// An empty element that follows the mouse on window level while a drag is on. Put it
/// in the view each frame (it registers again every paint).
pub(crate) fn follower<V: DragView>(view: &V, cx: &mut Context<V>) -> impl gpui::IntoElement {
    let on = view.dragging();
    let (auto, scroll) = (view.auto(), view.scroll());
    let me = cx.entity().downgrade();
    gpui::canvas(
        |_, _, _| {},
        move |_, _, window: &mut Window, _| {
            if !on {
                return;
            }
            let (auto2, scroll2, me2) = (auto.clone(), scroll.clone(), me.clone());
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || !outside(&scroll2, ev.position) {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                auto2.pointer.set(Some(ev.position));
                let _ = me2.update(cx, |v, cx| {
                    v.drag_to(ev.position, 0., cx);
                    cx.notify();
                });
                auto2.kick(me2.clone(), scroll2.clone(), cx);
            });
            let (auto3, scroll3, me3) = (auto.clone(), scroll.clone(), me.clone());
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                    return;
                }
                auto3.pointer.set(None);
                // inside, the mail itself takes the release
                if outside(&scroll3, ev.position) {
                    let _ = me3.update(cx, |v, cx| v.drag_end(cx));
                }
            });
        },
    )
    .size_0()
}

thread_local! {
    /// the reading pane has one at a time, kept here and not on the shell
    static READER: AutoScroll = AutoScroll::default();
}

impl DragView for Shell {
    fn dragging(&self) -> bool {
        self.mail_drag.is_some()
    }

    fn auto(&self) -> AutoScroll {
        READER.with(Clone::clone)
    }

    fn scroll(&self) -> ScrollHandle {
        self.find.scroll.clone()
    }

    fn drag_to(&mut self, at: Point<Pixels>, moved: f32, _: &mut Context<Self>) {
        let up = px(moved);
        if let Some(d) = self.mail_drag.as_mut() {
            d.y -= up;
            self.mail_dragged = true;
        }
        if let Some(start) = self.mail_drag {
            self.mail_pts = Some((start, at));
        }
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        self.mail_drag = None;
        if self.mail_dragged {
            self.mail_sel = self.mail_sel_cell.get();
        }
        self.mail_pts = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_no_scroll_outside_faster_with_distance() {
        assert_eq!(step(300., 100., 500.), 0.);
        assert_eq!(step(100., 100., 500.), 0.);
        assert!(step(99., 100., 500.) < 0.);
        assert!(step(501., 100., 500.) > 0.);
        // at the edge the slowest, far out capped
        assert!((step(501., 100., 500.) - (MIN_STEP + PER_PX)).abs() < 0.01);
        assert!(step(560., 100., 500.) > step(510., 100., 500.));
        assert_eq!(step(5000., 100., 500.), MAX_STEP);
        assert_eq!(step(-5000., 100., 500.), -MAX_STEP);
    }
}
