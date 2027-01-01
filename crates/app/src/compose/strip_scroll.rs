// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The big ribbon of a mail in a narrow window: what does not fit can be scrolled to, with
//! a small arrow at the side where more is. Before it was just cut off.

use lang::tr;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Pixels, ScrollHandle, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex};

use super::ComposeView;
use crate::theme::{Palette, spx};

const ARROW_W: f32 = 26.;
/// one click goes almost a whole width, so the last group stays in view
const STEP: f32 = 0.7;

/// Where is more: left, right.
fn more(offset: Pixels, max: Pixels) -> (bool, bool) {
    (offset < px(-0.5), offset > px(0.5) - max)
}

/// The offset after a click on an arrow, never past the ends.
fn stepped(offset: Pixels, width: Pixels, max: Pixels, right: bool) -> Pixels {
    let by = width * STEP;
    let to = if right { offset - by } else { offset + by };
    to.clamp(-max.max(px(0.)), px(0.))
}

fn now(handle: &ScrollHandle) -> (bool, bool) {
    more(handle.offset().x, handle.max_offset().x)
}

impl ComposeView {
    pub(super) fn scrolling_strip(&self, groups: Vec<AnyElement>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let handle = self.strip_scroll.clone();
        let shown = now(&handle);
        let (seen, this) = (handle.clone(), cx.entity().downgrade());
        // as wide as its buttons and not more: the main window puts a filler and the button
        // to make the ribbon small behind it, flex_1 here gave half of the width away
        let part = h_flex()
            .relative()
            .flex_initial()
            .min_w_0()
            .items_stretch()
            .child(
                h_flex()
                    .id("compose-strip")
                    .flex_initial()
                    .min_w_0()
                    .gap_1()
                    .items_stretch()
                    .overflow_x_scroll()
                    .track_scroll(&handle)
                    .children(groups),
            )
            // the real width is only known now: draw again when the arrows were wrong
            .child(
                gpui::canvas(
                    move |_, _, cx| {
                        if now(&seen) != shown {
                            let this = this.clone();
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0(),
            )
            .when(shown.0, |d| d.child(self.strip_arrow(false, p, cx)))
            .when(shown.1, |d| d.child(self.strip_arrow(true, p, cx)));
        crate::ribbon::big_strip(p).child(part)
    }

    fn strip_arrow(&self, right: bool, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, icon, tip) = if right {
            ("strip-right", IconName::ChevronRight, tr!("More buttons"))
        } else {
            ("strip-left", IconName::ChevronLeft, tr!("Back"))
        };
        let hover = p.raised;
        div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .w(spx(ARROW_W))
            .flex()
            .items_center()
            .justify_center()
            .bg(p.surface)
            .border_color(p.border)
            .text_color(p.text)
            .map(|d| if right { d.right_0().border_l_1() } else { d.left_0().border_r_1() })
            .cursor_pointer()
            .occlude()
            .hover(move |s| s.bg(hover))
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx))
            .on_click(cx.listener(move |v, _, _, cx| {
                let h = &v.strip_scroll;
                let mut at = h.offset();
                at.x = stepped(at.x, h.bounds().size.width, h.max_offset().x, right);
                h.set_offset(at);
                cx.notify();
            }))
            .child(Icon::new(icon).size(px(16.)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrow_only_where_more_is() {
        assert_eq!(more(px(0.), px(0.)), (false, false));
        assert_eq!(more(px(0.), px(300.)), (false, true));
        assert_eq!(more(px(-100.), px(300.)), (true, true));
        assert_eq!(more(px(-300.), px(300.)), (true, false));
    }

    #[test]
    fn a_click_stops_at_the_ends() {
        assert_eq!(stepped(px(0.), px(100.), px(300.), true), px(-70.));
        assert_eq!(stepped(px(-280.), px(100.), px(300.), true), px(-300.));
        assert_eq!(stepped(px(-20.), px(100.), px(300.), false), px(0.));
        assert_eq!(stepped(px(0.), px(100.), px(0.), true), px(0.));
    }
}
