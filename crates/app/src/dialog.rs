// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A confirmation dialog over the main window, for actions that are hard to undo
//! (many mails at once, empty a folder, delete a rule).

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// gets the text of the field, empty when the dialog has none
type OnYes = Box<dyn FnOnce(&mut Shell, String, &mut Context<Shell>)>;
/// checks the typed text before the dialog closes, Err is shown under the field
type Check = Box<dyn Fn(&str) -> Result<(), String>>;

/// the windows with a body of their own
enum Card {
    Stats(crate::views::stats_card::StatsCard),
    Rights(crate::views::folder_rights::RightsCard),
}

impl Card {
    fn title(&self) -> String {
        match self {
            Self::Stats(c) => tr!("Statistics of {name}", name = c.name),
            Self::Rights(c) => tr!("Permissions of {name}", name = c.name),
        }
    }
}

/// The box of a popup over the window: a line around it, small corners. All popups take this
/// one, so they look like the same program.
pub(crate) fn popup(id: &'static str, width: f32, p: &Palette) -> gpui::Stateful<gpui::Div> {
    v_flex()
        .id(id)
        .w(crate::theme::spx(width))
        .overflow_hidden()
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .rounded(px(6.))
        .shadow_lg()
        // a click in the box is no click on the dim layer
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// the space left and right of all in a popup
pub(crate) const POPUP_PAD: f32 = 20.;

pub struct Confirm {
    pub title: String,
    pub text: String,
    pub yes: String,
    /// red button, for deleting
    pub danger: bool,
    /// a dialog that asks a name has a text field
    input: Option<gpui::Entity<gpui_kit::component::input::InputState>>,
    /// only something to read: one Close button, no Cancel
    info: bool,
    on_yes: OnYes,
    /// a second choice next to the yes button, like "This event" next to "All events"
    alt: Option<(String, OnYes)>,
    /// a password field: dots on screen and the text as typed, not trimmed
    secret: bool,
    /// a window with its own body instead of the text
    card: Option<Card>,
    /// a text dialog that stays open on a bad text, with the reason under the field
    check: Option<Check>,
    error: Option<String>,
}

impl Confirm {
    pub(crate) fn has_input(&self) -> bool {
        self.input.is_some()
    }
}

impl Shell {
    /// Ask first, `f` runs only on the yes button.
    pub fn ask(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        yes: impl Into<String>,
        danger: bool,
        f: impl FnOnce(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.dialog = Some(Confirm {
            title: title.into(),
            text: text.into(),
            yes: yes.into(),
            danger,
            input: None,
            info: false,
            on_yes: Box::new(move |s, _, cx| f(s, cx)),
            alt: None,
            secret: false,
            card: None,
            check: None,
            error: None,
        });
        cx.notify();
    }

    /// Ask with two choices, the yes button on the right gets `second` (true), the
    /// other one `first` (false). Cancel does nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn ask_choice(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        first: impl Into<String>,
        second: impl Into<String>,
        danger: bool,
        f: impl Fn(&mut Shell, bool, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let f = std::rc::Rc::new(f);
        let g = f.clone();
        self.dialog = Some(Confirm {
            title: title.into(),
            text: text.into(),
            yes: second.into(),
            danger,
            input: None,
            info: false,
            on_yes: Box::new(move |s, _, cx| f(s, true, cx)),
            alt: Some((first.into(), Box::new(move |s, _, cx| g(s, false, cx)))),
            secret: false,
            card: None,
            check: None,
            error: None,
        });
        cx.notify();
    }

    /// The other choice of `ask_choice` was clicked.
    pub(crate) fn answer_alt(&mut self, cx: &mut Context<Self>) {
        if let Some(Confirm {
            alt: Some((_, f)), ..
        }) = self.dialog.take()
        {
            f(self, String::new(), cx);
        }
        cx.notify();
    }

    /// A Statistics window: header, the two groups, Open Statistics page and Close.
    pub(crate) fn inform_card(&mut self, card: crate::views::stats_card::StatsCard, cx: &mut Context<Self>) {
        self.dialog = Some(Confirm {
            title: String::new(),
            text: String::new(),
            yes: tr!("Close").into(),
            danger: false,
            input: None,
            info: true,
            on_yes: Box::new(|_, _, _| {}),
            alt: Some((tr!("Open Statistics page").into(), Box::new(|s, _, cx| s.open_stats(cx)))),
            secret: false,
            card: Some(Card::Stats(card)),
            check: None,
            error: None,
        });
        cx.notify();
    }

    /// The Permissions window of a folder, only to read.
    pub(crate) fn inform_rights(
        &mut self,
        card: crate::views::folder_rights::RightsCard,
        cx: &mut Context<Self>,
    ) {
        self.ask("", "", tr!("Close"), false, |_, _| {}, cx);
        if let Some(d) = &mut self.dialog {
            d.info = true;
            d.card = Some(Card::Rights(card));
        }
    }

    /// Ask for a short text (a name), `f` gets it trimmed and only when not empty.
    #[allow(clippy::too_many_arguments)]
    pub fn ask_text(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        placeholder: &str,
        yes: impl Into<String>,
        f: impl FnOnce(&mut Shell, String, &mut Context<Shell>) + 'static,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.to_owned();
        let input = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx).placeholder(placeholder)
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        // once more after this frame: a right click menu that opened the dialog gives
        // the focus back to the folder tree when it closes, and then typing went nowhere
        let again = input.clone();
        window.defer(cx, move |window, cx| {
            again.update(cx, |s, cx| s.focus(window, cx));
        });
        self.dialog = Some(Confirm {
            title: title.into(),
            text: text.into(),
            yes: yes.into(),
            danger: false,
            input: Some(input),
            info: false,
            on_yes: Box::new(f),
            alt: None,
            secret: false,
            card: None,
            check: None,
            error: None,
        });
        cx.notify();
    }

    /// Ask for a password: a field with dots, `f` gets it as typed (not empty).
    pub fn ask_secret(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        yes: impl Into<String>,
        f: impl FnOnce(&mut Shell, String, &mut Context<Shell>) + 'static,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx)
                .masked(true)
                .placeholder(tr!("Password"))
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.dialog = Some(Confirm {
            title: title.into(),
            text: text.into(),
            yes: yes.into(),
            danger: false,
            input: Some(input),
            info: false,
            on_yes: Box::new(f),
            alt: None,
            secret: true,
            card: None,
            check: None,
            error: None,
        });
        cx.notify();
    }

    /// The text field of the open dialog starts with this (a rename shows the name).
    pub(crate) fn prefill_dialog(
        &mut self,
        text: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(input) = self.dialog.as_ref().and_then(|d| d.input.clone()) {
            input.update(cx, |s, cx| s.set_value(text, window, cx));
        }
    }

    /// The open text dialog checks the text first, a bad one keeps it open with the
    /// reason under the field in stead of a notice behind it.
    pub(crate) fn check_dialog(&mut self, f: impl Fn(&str) -> Result<(), String> + 'static) {
        if let Some(d) = self.dialog.as_mut()
            && d.input.is_some()
        {
            d.check = Some(Box::new(f));
        }
    }

    pub(crate) fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        if yes && let Some(d) = self.dialog.as_mut() {
            // a empty field closed the dialog without a word, now it stays and says why
            let empty = d.input.as_ref().is_some_and(|i| {
                let v = i.read(cx).value();
                if d.secret { v.is_empty() } else { v.trim().is_empty() }
            });
            if empty {
                d.error = Some(tr!("Type something first").into());
                cx.notify();
                return;
            }
            let bad = match (&d.check, &d.input) {
                (Some(check), Some(i)) => {
                    let v = i.read(cx).value();
                    let v = if d.secret { v.to_string() } else { v.trim().to_owned() };
                    check(&v).err()
                }
                _ => None,
            };
            if bad.is_some() {
                d.error = bad;
                cx.notify();
                return;
            }
        }
        if let Some(d) = self.dialog.take()
            && yes
        {
            let text = d
                .input
                .as_ref()
                .map(|i| {
                    let v = i.read(cx).value();
                    if d.secret { v.to_string() } else { v.trim().to_owned() }
                })
                .unwrap_or_default();
            if d.input.is_some() && text.is_empty() {
                return;
            }
            (d.on_yes)(self, text, cx);
        }
        cx.notify();
    }

    /// The dim layer with the dialog, None when nothing is asked.
    pub fn dialog_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let d = self.dialog.as_ref()?;
        let card_body = d.card.as_ref().map(|c| match c {
            Card::Stats(c) => crate::views::stats_card::body(c, p),
            Card::Rights(c) => crate::views::folder_rights::body(c, p),
        });
        let title = d.card.as_ref().map_or_else(|| d.title.clone(), Card::title);
        // only words, like the dialogs of the desktop: the red button tells already that it
        // can not be undone
        let head = h_flex()
            .pl(px(POPUP_PAD))
            .pr_2()
            .pt_2()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                Button::new("confirm-x")
                    .ghost()
                    .icon(gpui_kit::assets::IconName::X)
                    .tooltip(tr!("Close"))
                    .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx))),
            );
        let body = v_flex()
            .px(px(POPUP_PAD))
            .pt_1()
            .pb_4()
            .gap_2()
            .when(!d.text.is_empty(), |b| {
                b.child(div().text_sm().line_height(gpui::relative(1.45)).child(d.text.clone()))
            })
            .children(d.input.as_ref().map(gpui_kit::component::input::Input::new))
            .children(
                d.error
                    .as_ref()
                    .map(|e| div().text_sm().text_color(p.danger).child(e.clone())),
            );
        // the buttons on the card itself, no own band: with a tinted band and a line the
        // card looked like two blocks glued together
        let footer = h_flex()
            .px(px(POPUP_PAD))
            .pb_4()
            .gap_2()
            .items_center()
            .justify_end()
            .when(d.danger && !d.info, |f| {
                // the red one is never the default, tell it so Enter is no surprise
                f.child(div().flex_1().text_xs().text_color(p.muted).child(tr!("Enter cancels")))
            })
            .when(!d.info, |f| {
                f.child(
                    Button::new("confirm-no")
                        .outline()
                        .label(tr!("Cancel"))
                        .min_w(crate::theme::spx(96.))
                        .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx))),
                )
            })
            .children(d.alt.as_ref().map(|(label, _)| {
                Button::new("confirm-alt")
                    .outline()
                    .label(label.clone())
                    .min_w(crate::theme::spx(96.))
                    .on_click(cx.listener(|this, _, _, cx| this.answer_alt(cx)))
            }))
            .child({
                let b = Button::new("confirm-yes")
                    .label(d.yes.clone())
                    .min_w(crate::theme::spx(96.))
                    .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx)));
                // only something to read: Close is a plain button, not the big accent one
                if d.danger { b.danger() } else if d.info { b.outline() } else { b.primary() }
            });
        let card = popup("confirm-card", 440., p)
            .child(head)
            .map(|c| match card_body {
                Some(b) => c.child(b),
                None => c.child(body),
            })
            .child(footer);
        let layer = div()
            .id("confirm-layer")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0., 0., 0., 0.35))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx)))
            .child(card);
        // Esc is Cancel, Enter the button on the right, when that is red Enter is Cancel too
        Some(
            self.modal_keys(layer, crate::modal::Modal::Confirm, cx)
                .into_any_element(),
        )
    }
}
