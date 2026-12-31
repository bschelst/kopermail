// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The page of the mail text: a drag selection that goes above or below it scrolls
//! the page along (like the reading pane), and the link under the mouse shows its
//! real address at the bottom, a protected (safe links) one unwrapped.

use lang::tr;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Pixels, Point, ScrollHandle,
    Styled as _, div,
};

use super::ComposeView;
use crate::theme::Palette;
use crate::views::drag_scroll::{AutoScroll, DragView};

#[derive(Default)]
pub(crate) struct PageScroll {
    pub handle: ScrollHandle,
    auto: AutoScroll,
    /// the editor drags a selection, copied at each frame
    dragging: bool,
}

impl ComposeView {
    /// at each frame, before the page is made
    pub(super) fn page_follow(&mut self, cx: &mut Context<Self>) {
        self.page.dragging = self.editor.read(cx).is_dragging();
    }

    /// PgUp, PgDn (with shift: select). False for an other key or a page not drawn yet.
    pub(super) fn page_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let down = match key {
            "pagedown" => true,
            "pageup" => false,
            _ => return false,
        };
        let view = self.page.handle.bounds().size.height;
        if view <= gpui::px(0.) {
            return false;
        }
        // the same step as the reader: the view less one line, the last line stays in sight
        let step = (view - gpui::px(40.)).max(gpui::px(40.));
        crate::views::find::page_scroll(&self.page.handle, key, cx);
        self.editor.update(cx, |e, cx| e.page(down, shift, step, cx));
        true
    }

    /// The address of the link under the mouse, at the bottom left of the page.
    pub(super) fn link_status(&self, p: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let url = self.editor.read(cx).hover_link()?.to_owned();
        Some(
            div()
                .absolute()
                .left_4()
                .bottom_1()
                .max_w_2_3()
                .px_2()
                .py_0p5()
                .rounded_sm()
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .text_xs()
                .flex()
                .gap_2()
                .child(crate::views::link_unwrap::status_link(&url, p))
                // outlook says it the same way, a plain click is for typing
                .child(div().flex_none().text_color(p.muted).child(if cfg!(target_os = "macos") {
                    tr!("Cmd+click to open")
                } else {
                    tr!("Ctrl+click to open")
                }))
                .into_any_element(),
        )
    }
}

impl DragView for ComposeView {
    fn dragging(&self) -> bool {
        self.page.dragging
    }

    fn auto(&self) -> AutoScroll {
        self.page.auto.clone()
    }

    fn scroll(&self) -> ScrollHandle {
        self.page.handle.clone()
    }

    fn drag_to(&mut self, at: Point<Pixels>, _moved: f32, cx: &mut Context<Self>) {
        // the editor keeps its start as a place in the text, a scroll does not move it
        self.editor.update(cx, |e, cx| e.drag_head_to(at, cx));
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        self.page.dragging = false;
        self.editor.update(cx, |e, cx| e.end_drag(cx));
    }
}
