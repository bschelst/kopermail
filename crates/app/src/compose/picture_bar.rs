// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The bar over the text when a picture is selected: border, shadow, 3d frame, round
//! corners and size. Every click is one undo step in the editor.

use lang::{tk, tr};
use gpui::{Context, Div, ParentElement as _, SharedString, Styled as _, div, prelude::*, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex};
use richtext::{Border, ImageFx, SCALES};

use super::ComposeView;
use crate::theme::Palette;

/// grey, black, the accent blue of outlook, a lighter blue
pub(super) const SWATCHES: [(u32, &str); 4] = [
    (0x808080, tk!("Grey")),
    (0x000000, tk!("Black")),
    (0x0f6cbd, tk!("Accent")),
    (0x2b88d8, tk!("Blue")),
];

fn label(p: &Palette, text: &'static str) -> Div {
    div().text_xs().text_color(p.muted).child(text)
}

fn sep(p: &Palette) -> Div {
    div().w(px(1.)).h(px(18.)).bg(p.border)
}

/// The colour picker of "More colours", a pick goes on the selected picture.
pub(super) fn border_picker(
    subs: &mut Vec<gpui::Subscription>,
    window: &mut gpui::Window,
    cx: &mut Context<ComposeView>,
) -> gpui::Entity<ColorPickerState> {
    use gpui::AppContext as _;
    let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(gpui::rgb(SWATCHES[0].0)));
    subs.push(cx.subscribe_in(
        &picker,
        window,
        |v: &mut ComposeView, _, ev: &ColorPickerEvent, window, cx| {
            let ColorPickerEvent::Change(Some(c)) = ev else {
                return;
            };
            v.set_border_color(rgb_of(*c), window, cx);
        },
    ));
    picker
}

/// 0xrrggbb of a colour, the alpha is left out (a border is solid)
fn rgb_of(c: gpui::Hsla) -> u32 {
    let rgb = c.to_rgb();
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (byte(rgb.r) << 16) | (byte(rgb.g) << 8) | byte(rgb.b)
}

impl ComposeView {
    /// Border colour of the selected picture, a border comes when it had none.
    fn set_border_color(&mut self, color: u32, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let editor = self.editor.clone();
        // the text keeps the keys, ctrl+z takes this back
        let focus = editor.read(cx).focus.clone();
        window.focus(&focus, cx);
        editor.update(cx, |e, cx| {
            let Some((_, _, fx)) = e.selected_picture() else {
                return;
            };
            let mut fx = fx.unwrap_or_default();
            fx.border_color = color & 0xff_ffff;
            // a colour without a border shows nothing, take the thin one then
            if fx.border == Border::None {
                fx.border = Border::Thin;
            }
            e.set_picture_fx(fx, cx);
        });
    }

    /// A toggle of the bar. `text` None: only the icon, the tip says what it is
    #[allow(clippy::too_many_arguments)]
    fn fx_button(
        &self,
        id: impl Into<gpui::ElementId>,
        icon: IconName,
        text: Option<&'static str>,
        tip: &'static str,
        on: bool,
        change: impl Fn(&mut ImageFx) + 'static,
        cx: &mut Context<Self>,
    ) -> Button {
        let editor = self.editor.clone();
        let b = Button::new(id).icon(icon).small().ghost().selected(on).tooltip(tip);
        let b = match text {
            Some(t) => b.label(t),
            None => b,
        };
        b.on_click(cx.listener(move |_, _, window, cx| {
                // the text keeps the keys, ctrl+z takes this back
                let focus = editor.read(cx).focus.clone();
                window.focus(&focus, cx);
                editor.update(cx, |e, cx| {
                    let mut fx = e
                        .selected_picture()
                        .and_then(|(_, _, fx)| fx)
                        .unwrap_or_default();
                    change(&mut fx);
                    e.set_picture_fx(fx, cx);
                });
            }))
    }

    fn swatch(&self, color: u32, name: &'static str, on: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        div()
            .id(SharedString::from(format!("picfx-color-{color:06x}")))
            .size(px(18.))
            .bg(gpui::rgb(color))
            .border_2()
            .border_color(if on { p.accent } else { p.border })
            .cursor_pointer()
            .hover(|s| s.border_color(p.text))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx))
            .on_click(cx.listener(move |v, _, window, cx| v.set_border_color(color, window, cx)))
    }

    /// Shown while one picture in the text is selected.
    pub(super) fn picture_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.html || self.preview_on {
            return None;
        }
        let (_, _, fx) = self.editor.read(cx).selected_picture()?;
        let fx = fx.unwrap_or_default();
        // groups like the ribbon: a small title over its buttons, a line between them
        let group = |title: &'static str, body: Div| {
            gpui_kit::component::v_flex()
                .gap_0p5()
                .child(label(p, title))
                .child(body.items_center())
        };
        let mut border = h_flex().gap_1();
        for (b, icon, tip) in [
            (Border::None, IconName::Ban, tr!("No border")),
            (Border::Thin, IconName::Square, tr!("Thin border")),
            (Border::Thick, IconName::SquareSquare, tr!("Thick border")),
        ] {
            border = border.child(self.fx_button(
                SharedString::from(format!("picfx-border-{tip}")),
                icon,
                None,
                tip,
                fx.border == b,
                move |f| f.border = b,
                cx,
            ));
        }
        border = border.child(div().w(px(4.)));
        for (c, name) in SWATCHES {
            let on = fx.border != Border::None && fx.border_color == c;
            border = border.child(self.swatch(c, lang::text(name), on, p, cx));
        }
        // any other colour: the full picker, its button shows the colour now
        let other = fx.border != Border::None && !SWATCHES.iter().any(|(c, _)| *c == fx.border_color);
        border = border.child(
            div()
                .id("picfx-more-colors")
                .when(other, |d| d.border_b_2().border_color(p.accent))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr!("More colours")).build(window, cx))
                .child(ColorPicker::new(&self.border_picker).small().icon(IconName::Palette)),
        );
        let effects = h_flex()
            .gap_1()
            .child(self.fx_button(
                "picfx-shadow",
                IconName::Layers,
                Some(tr!("Shadow")),
                tr!("A soft shadow under the picture"),
                fx.shadow,
                |f| f.shadow = !f.shadow,
                cx,
            ))
            .child(self.fx_button(
                "picfx-bevel",
                IconName::Box,
                Some("3D"),
                tr!("A raised 3D frame"),
                fx.bevel,
                |f| f.bevel = !f.bevel,
                cx,
            ))
            .child(self.fx_button(
                "picfx-rounded",
                IconName::SquareRoundCorner,
                Some(tr!("Rounded")),
                tr!("Round corners"),
                fx.rounded,
                |f| f.rounded = !f.rounded,
                cx,
            ));
        let plain = fx.is_plain();
        let row = h_flex()
            .flex_wrap()
            .gap_3()
            .items_end()
            .px_3()
            .py_1p5()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .self_center()
                    .child(
                        gpui_kit::component::Icon::new(IconName::Image)
                            .small()
                            .text_color(p.muted),
                    )
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Picture"))),
            )
            .child(sep(p).self_center())
            .child(group(tr!("Border"), border))
            .child(sep(p).self_center())
            .child(group(tr!("Effects"), effects))
            .child(sep(p).self_center())
            .child(group(tr!("Size"), h_flex().child(self.size_menu(fx.scale))))
            .child(sep(p).self_center())
            .child(
                self.fx_button(
                    "picfx-reset",
                    IconName::RotateCcw,
                    Some(tr!("Reset")),
                    tr!("Back to the picture as it was"),
                    false,
                    |f| *f = ImageFx::default(),
                    cx,
                )
                .disabled(plain),
            );
        Some(row)
    }

    /// Size as one dropdown in stead of four buttons, only 4 choices so no scroll
    fn size_menu(&self, now: u8) -> impl IntoElement {
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let editor = self.editor.clone();
        Button::new("picfx-size")
            .icon(IconName::Maximize2)
            .label(format!("{now}%"))
            .small()
            .ghost()
            .dropdown_caret(true)
            .tooltip(tr!("Size of the picture in the mail"))
            .dropdown_menu(move |mut menu, _, _| {
                for z in SCALES {
                    let editor = editor.clone();
                    menu = menu.item(PopupMenuItem::new(format!("{z}%")).checked(z == now).on_click(
                        move |_, window, cx| {
                            // the text keeps the keys, ctrl+z takes this back
                            let focus = editor.read(cx).focus.clone();
                            window.focus(&focus, cx);
                            editor.update(cx, |e, cx| {
                                let mut fx = e
                                    .selected_picture()
                                    .and_then(|(_, _, fx)| fx)
                                    .unwrap_or_default();
                                fx.scale = z;
                                e.set_picture_fx(fx, cx);
                            });
                        },
                    ));
                }
                menu
            })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_picked_colour_becomes_rgb() {
        assert_eq!(super::rgb_of(gpui::rgb(0x12_34_56).into()), 0x12_34_56);
        assert_eq!(super::rgb_of(gpui::hsla(0., 0., 1., 0.5)), 0xff_ff_ff);
    }
}
