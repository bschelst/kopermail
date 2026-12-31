// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The title bar of a mail in its own window: like the main window and the compose
//! window, our own bar with the app icon, the subject and min/max/close. It moves the
//! window, a double click maximizes. With "Use the system title bar": nothing here.

use lang::tr;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::h_flex;

use crate::mail_window::MailWindow;
use crate::theme::Palette;

/// the height of the bar, the same as the compose window
const BAR_H: f32 = 34.;

/// The text in the bar: the subject, a mail without one says so.
pub(crate) fn bar_title(subject: &str) -> SharedString {
    if subject.trim().is_empty() {
        tr!("(no subject)").into()
    } else {
        subject.to_owned().into()
    }
}

impl MailWindow {
    pub(crate) fn title_strip(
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
        if !own {
            // the frame of the desktop has the title and the buttons
            return div().into_any_element();
        }
        let buttons = crate::chrome::draws_buttons(window, system_bar);
        let on_close: crate::chrome::OnClose =
            std::rc::Rc::new(|window, _| window.remove_window());
        let bar = h_flex()
            .flex_none()
            .h(crate::theme::spx(BAR_H))
            .pl(px(10.) + crate::chrome::left_inset(window, system_bar))
            .gap_2()
            .items_center()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.border)
            .child(
                gpui::img(crate::views::shell::logo())
                    .size(px(16.))
                    .flex_none(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(bar_title(&self.msg.subject)),
            )
            .when(buttons, |b| {
                b.child(crate::chrome::window_buttons(p, window, on_close))
            });
        crate::chrome::title_bar(bar, window, cx, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_subject_gets_a_title() {
        assert_eq!(bar_title("  ").as_ref(), tr!("(no subject)"));
        assert_eq!(bar_title("Plan").as_ref(), "Plan");
    }
}
