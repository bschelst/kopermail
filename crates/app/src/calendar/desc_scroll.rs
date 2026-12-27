// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The box of the description in the event form scrolls, and goes along with the cursor.
//! It had a fixed height without that, the end of a long text could not be seen.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Entity, IntoElement, Pixels, ScrollHandle, Styled as _, point, px};

use crate::editor::RichEditor;

/// so the cursor does not stick against the edge
const EDGE: Pixels = px(6.);

#[derive(Clone, Default)]
pub(super) struct DescScroll {
    pub handle: ScrollHandle,
    /// where the cursor was in the text at the last paint. Only a cursor that moved is
    /// followed, else the wheel could never leave it
    caret: Rc<Cell<Option<(i32, i32)>>>,
}

/// The scroll offset (0 or below) that shows a caret, None when it is in sight already.
/// `caret` is its top in the window, `view` the top and bottom of the box.
fn follow(offset: Pixels, max: Pixels, view: (Pixels, Pixels), caret: Pixels, h: Pixels) -> Option<Pixels> {
    let (top, bottom) = (view.0 + EDGE, view.1 - EDGE);
    let by = if caret < top {
        top - caret
    } else if caret + h > bottom {
        bottom - caret - h
    } else {
        return None;
    };
    let next = (offset + by).max(-max).min(px(0.));
    (next != offset).then_some(next)
}

impl DescScroll {
    /// Goes after the box, so the text is painted and the place of the cursor is known.
    pub(super) fn follower(&self, editor: Entity<RichEditor>) -> impl IntoElement + use<> {
        let this = self.clone();
        gpui::canvas(
            |_, _, _| {},
            move |_, (), window, cx| {
                let Some((at, h)) = editor.read(cx).caret_point() else {
                    return;
                };
                let (view, offset) = (this.handle.bounds(), this.handle.offset());
                let in_text = at - view.origin - offset;
                let now = (f32::from(in_text.x).round() as i32, f32::from(in_text.y).round() as i32);
                // the first paint is no move, a text that opens stays at its start
                if this.caret.replace(Some(now)).is_none_or(|old| old == now) {
                    return;
                }
                let max = this.handle.max_offset().y.max(px(0.));
                if let Some(y) = follow(offset.y, max, (view.top(), view.bottom()), at.y, h) {
                    this.handle.set_offset(point(offset.x, y));
                    window.defer(cx, |window, _| window.refresh());
                }
            },
        )
        .absolute()
        .size_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: (Pixels, Pixels) = (px(100.), px(220.));

    #[test]
    fn a_cursor_in_sight_moves_nothing() {
        assert_eq!(follow(px(-40.), px(300.), VIEW, px(150.), px(16.)), None);
    }

    #[test]
    fn a_cursor_below_or_above_the_box_comes_in_sight() {
        // the bottom of the cursor lands on the edge
        assert_eq!(follow(px(0.), px(300.), VIEW, px(260.), px(16.)), Some(px(-62.)));
        assert_eq!(follow(px(-200.), px(300.), VIEW, px(20.), px(16.)), Some(px(-114.)));
    }

    #[test]
    fn never_past_the_start_or_the_end() {
        assert_eq!(follow(px(0.), px(30.), VIEW, px(400.), px(16.)), Some(px(-30.)));
        assert_eq!(follow(px(-3.), px(300.), VIEW, px(90.), px(16.)), Some(px(0.)));
        assert_eq!(follow(px(0.), px(0.), VIEW, px(400.), px(16.)), None, "nothing to scroll");
    }
}
