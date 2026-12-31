// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The quick access buttons of outlook: Save, Undo, Redo and the previous / next item.
//! In a window of its own they sit in the title bar, in a tab of the main window at
//! the left of the compose header.

use lang::tr;
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex};

use super::ComposeView;
use crate::theme::Palette;

/// height of the own title bar of the compose window
const BAR_H: f32 = 34.;

impl ComposeView {
    /// The list of the main window has a mail before (-1) or after (1) the open one.
    /// Never in a tab: the tab lies over the list, a other mail did open behind it and
    /// nobody saw that.
    fn can_step(&self, delta: isize, cx: &gpui::App) -> bool {
        !self.embedded
            && self
                .shell
                .upgrade()
                .is_some_and(|s| s.read(cx).can_step(delta))
    }

    fn step_item(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.upgrade() {
            // later, the main window may be busy with this one right now
            cx.defer(move |cx| shell.update(cx, |s, cx| s.step(delta, cx)));
        }
    }

    /// The small buttons: five in a window of its own, in a tab without the two arrows.
    pub(super) fn quick_buttons(&self, cx: &mut Context<Self>) -> Div {
        let (undo, redo) = {
            let e = self.editor.read(cx);
            (e.can_undo(), e.can_redo())
        };
        let (prev, next) = (self.can_step(-1, cx), self.can_step(1, cx));
        let btn = |id: &'static str, icon: IconName, tip: &'static str, on: bool| {
            Button::new(id)
                .icon(icon)
                .xsmall()
                .ghost()
                .tab_stop(false)
                .disabled(!on)
                .tooltip(tip)
        };
        h_flex()
            .gap_0p5()
            .items_center()
            .child(
                btn("qa-save", IconName::Save, tr!("Save (Ctrl+S)"), !self.busy)
                    .on_click(cx.listener(|v, _, window, cx| v.save(false, window, cx))),
            )
            .child(
                btn("qa-undo", IconName::Undo2, tr!("Undo (Ctrl+Z)"), undo).on_click(cx.listener(
                    |v, _, _, cx| v.editor.update(cx, |e, cx| e.undo_step(cx)),
                )),
            )
            .child(
                btn("qa-redo", IconName::Redo2, tr!("Redo (Ctrl+Y)"), redo).on_click(cx.listener(
                    |v, _, _, cx| v.editor.update(cx, |e, cx| e.redo_step(cx)),
                )),
            )
            .when(!self.embedded, |row| {
                row.child(
                    btn("qa-prev", IconName::ArrowUp, tr!("Previous Item (Ctrl+,)"), prev)
                        .on_click(cx.listener(|v, _, _, cx| v.step_item(-1, cx))),
                )
                .child(
                    btn("qa-next", IconName::ArrowDown, tr!("Next Item (Ctrl+.)"), next)
                        .on_click(cx.listener(|v, _, _, cx| v.step_item(1, cx))),
                )
            })
    }

    /// Ctrl+S, Ctrl+, and Ctrl+. like outlook. True when the key was ours.
    pub(super) fn quick_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &ev.keystroke;
        if !k.modifiers.secondary() || k.modifiers.shift || k.modifiers.alt {
            return false;
        }
        match k.key.as_str() {
            "s" if !self.busy => self.save(false, window, cx),
            "," if self.can_step(-1, cx) => self.step_item(-1, cx),
            "." if self.can_step(1, cx) => self.step_item(1, cx),
            _ => return false,
        }
        true
    }

    /// "subject - Message (HTML)" like the title of outlook.
    fn window_title(&self, cx: &gpui::App) -> SharedString {
        let kind = if self.html { "HTML" } else { tr!("Plain Text") };
        tr!("{subject} - Message ({kind})", subject = self.tab_title(cx), kind = kind).into()
    }

    /// The top bar of a compose window of its own: the quick buttons, the title and,
    /// with our own title bar, the window buttons. It moves the window.
    pub(super) fn title_strip(
        &self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let system_bar = self
            .shell
            .upgrade()
            .is_some_and(|s| s.read(cx).settings.appearance.system_title_bar);
        let system_bar = crate::chrome::opened_with(window, cx, system_bar);
        crate::chrome::ask_own_frame(window, cx, system_bar);
        let own = crate::chrome::is_title_bar(window, system_bar);
        let buttons = crate::chrome::draws_buttons(window, system_bar);
        let me = cx.entity().downgrade();
        let on_close: crate::chrome::OnClose = std::rc::Rc::new(move |window, cx| {
            let _ = me.update(cx, |v, cx| v.close_request(window, cx));
        });
        let bar = h_flex()
            .flex_none()
            .h(crate::theme::spx(BAR_H))
            .pl(px(8.) + crate::chrome::left_inset(window, system_bar))
            .gap_3()
            .items_center()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.border)
            .child(div().occlude().child(self.quick_buttons(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(self.window_title(cx)),
            )
            .when(buttons, |b| {
                b.child(crate::chrome::window_buttons(p, window, on_close))
            });
        crate::chrome::title_bar(bar, window, cx, own)
    }
}
