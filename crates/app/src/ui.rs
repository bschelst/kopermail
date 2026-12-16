// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Small building blocks: rows, buttons, toggles. 1px borders, no heavy shadows.
//!
//! Button roles, the same on every page (gpui_kit variants):
//! - primary: the one main action of a screen, dialog or form (Save, Send, Create, OK, Add account)
//! - outline: other actions with a text label in pages, forms and dialogs (Cancel, Import,
//!   Export, Choose file, Copy)
//! - ghost: icon-only buttons, toolbar and row hover actions, and text links inside text
//! - danger: anything that deletes, removes, clears or signs out, also the confirm button of
//!   such a dialog
//!
//! Toggles keep their own on/off look (primary or outline when on, ghost when off).
//! The div buttons below follow it too: `button` is primary or outline, `danger_button` is danger.

use gpui::{
    Div, ElementId, IntoElement, ParentElement, SharedString, Stateful, Styled, div, prelude::*, px,
};

use crate::theme::Palette;

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: &Palette,
    primary: bool,
) -> Stateful<Div> {
    let (bg, fg, border) = if primary {
        (p.accent, p.on_accent, p.accent)
    } else {
        (p.surface, p.text, p.border)
    };
    let hover = p.raised;
    div()
        .id(id)
        .px_3()
        .py_1()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .cursor_pointer()
        .when(!primary, |d| d.hover(move |s| s.bg(hover)))
        .active(|s| s.opacity(0.8))
        .child(label.into())
}

/// Same shape as `button`, for delete, remove and sign out. In the theme colour: a
/// red one was the only red button of the app and stood out too much.
pub fn danger_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: &Palette,
) -> Stateful<Div> {
    let bg = p.accent;
    div()
        .id(id)
        .px_3()
        .py_1()
        .border_1()
        .border_color(bg)
        .bg(bg)
        .text_color(p.on_accent)
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.8))
        .child(label.into())
}

/// A segmented choice, the selected one gets the accent underline.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: &Palette,
    selected: bool,
) -> Stateful<Div> {
    let raised = p.raised;
    div()
        .id(id)
        .px_3()
        .py_1()
        .border_b_2()
        .border_color(if selected {
            p.accent
        } else {
            gpui::transparent_black()
        })
        .text_color(if selected { p.text } else { p.muted })
        .cursor_pointer()
        .hover(move |s| s.bg(raised))
        .child(label.into())
}

/// One option of a one-of-N choice: a bordered box, the picked one gets the accent
/// border on the selected colour. Looks like a control, not like the tabs `chip` makes.
pub fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: &Palette,
    selected: bool,
) -> Stateful<Div> {
    let raised = p.raised;
    // a full accent block on every choice made a page of orange blocks, now only the
    // border says wich one is picked
    div()
        .id(id)
        .min_w(crate::theme::spx(56.))
        .flex()
        .justify_center()
        .px_3()
        .py_1()
        .border_1()
        .border_color(if selected { p.accent } else { p.border })
        .bg(if selected { p.selected } else { p.surface })
        .text_color(p.text)
        .cursor_pointer()
        .when(!selected, |d| d.hover(move |s| s.bg(raised)))
        .active(|s| s.opacity(0.8))
        .child(label.into())
}

/// A box with a label, for lists where more than one can be on.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    p: &Palette,
) -> Stateful<Div> {
    let raised = p.raised;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .py_0p5()
        .cursor_pointer()
        .hover(move |s| s.bg(raised))
        .child(
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(if checked { p.accent } else { p.muted })
                .bg(if checked { p.accent } else { p.surface })
                .text_color(p.on_accent)
                .when(checked, |d| {
                    d.child(
                        gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Check)
                            .size(px(12.)),
                    )
                }),
        )
        .child(div().text_color(p.text).child(label.into()))
}

/// Off: an outlined track with a muted knob, on: filled with the accent. A round
/// knob and always a border, so off does not look like greyed out.
pub fn switch(on: bool, p: &Palette) -> Div {
    div()
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(if on { p.accent } else { p.muted })
        .bg(if on { p.accent } else { p.surface })
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .px(px(3.))
        .child(
            div()
                .size(px(12.))
                .rounded_full()
                .bg(if on { p.on_accent } else { p.muted }),
        )
}

/// how far the explanation under the name of a setting steps in
const DESC_INDENT: f32 = 12.;

/// the label column of a settings row keeps at least this, a wider control goes under it
const ROW_LABEL_MIN: f32 = 220.;

/// label + description on the left, control on the right. In a narrow window the
/// control wraps under the label (right aligned) instead of running off the edge.
pub fn row(
    label: impl Into<SharedString>,
    desc: Option<&str>,
    control: impl IntoElement,
    p: &Palette,
) -> Div {
    let label: SharedString = label.into();
    let mut left = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(div().text_color(p.text).child(label));
    if let Some(d) = desc {
        left = left.child(
            // a step in, so you see it belongs to the name above it
            div()
                .pl(crate::theme::spx(DESC_INDENT))
                .text_sm()
                .text_color(p.muted)
                .child(SharedString::from(d.to_owned())),
        );
    }
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_6()
        .gap_y_2()
        .py_3()
        .border_b_1()
        .border_color(p.border)
        // no icon tile in front any more: a tinted tile on every row was noise, and rows
        // without one started on an other edge. Name and text now share one left edge
        .child(div().flex().flex_1().min_w(crate::theme::spx(ROW_LABEL_MIN)).child(left))
        // flex_none pushed the row wider then the dialog at 1024 px, the toggles behind
        // a long browser path were not reachable anymore
        .child(
            div()
                .ml_auto()
                .min_w_0()
                .max_w_full()
                .flex()
                .justify_end()
                .child(control),
        )
}

/// A long text (a path) cut in the middle: "/home/me/…/profile". Short ones stay.
pub fn middle_ellipsis(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max || max < 5 {
        return text.to_owned();
    }
    // a bit more of the end, there is the name that matters
    let tail = (max - 1) / 2 + (max - 1) % 2;
    let head = max - 1 - tail;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(n - tail).collect();
    format!("{start}…{end}")
}

/// The width of the open/close arrow in front of a folder group.
pub const ARROW: f32 = 18.;

/// The box for that arrow, empty it keeps the names in one line.
pub fn arrow_slot() -> Div {
    div()
        .w(px(ARROW))
        .h(px(ARROW))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
}

/// How much of the whole a part is, 0 to 1, for a bar.
pub fn share(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.
    } else {
        (part as f64 / whole as f64).clamp(0., 1.) as f32
    }
}

/// A path as muted text, cut in the middle when long, the whole one in a tooltip.
pub fn path_text(id: impl Into<ElementId>, path: &str, max: usize, p: &Palette) -> Stateful<Div> {
    let shown = middle_ellipsis(path, max);
    let full = SharedString::from(path.to_owned());
    let cut = shown != path;
    div()
        .id(id)
        .min_w_0()
        .text_sm()
        .text_color(p.muted)
        .whitespace_nowrap()
        .overflow_hidden()
        .child(SharedString::from(shown))
        .when(cut, move |d| {
            d.tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx)
            })
        })
}

pub fn toggle_row(
    id: impl Into<ElementId>,
    label: &str,
    desc: Option<&str>,
    on: bool,
    p: &Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .child(row(label.to_owned(), desc, switch(on, p), p))
}

pub fn heading(title: &str, p: &Palette) -> Div {
    div()
        .text_2xl()
        .text_color(p.text)
        .pb_4()
        .child(SharedString::from(title.to_owned()))
}

/// A bold title on the left and its buttons on the right, one line. The S/MIME and PGP
/// pages use it for every block, so all share one left and one right edge.
pub fn title_row(title: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_x_3()
        .gap_y_1()
        .py_2()
        .child(
            div()
                .flex_1()
                .min_w(crate::theme::spx(ROW_LABEL_MIN))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(div().ml_auto().flex().gap_2().child(control))
}

/// A heading over a group of rows on a settings page, on the same left edge as the rows.
pub fn section_title(text: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .pt_8()
        .pb_2()
        .border_b_1()
        .border_color(p.border)
        .text_base()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.text)
        .child(text.into())
}

/// A section title with one grey line under it what the section is for. Same look as
/// `section_title`, every page had his own version of this before
pub fn section_title_with(
    text: impl Into<SharedString>,
    explain: impl Into<SharedString>,
    p: &Palette,
) -> Div {
    gpui_kit::component::v_flex()
        .pt_8()
        .pb_2()
        .gap_0p5()
        .border_b_1()
        .border_color(p.border)
        .child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(text.into()),
        )
        .child(
            div()
                .pl(crate::theme::spx(DESC_INDENT))
                .text_sm()
                .text_color(p.muted)
                .child(explain.into()),
        )
}

/// Helper text under or between rows: the same size as the text of a row, else two
/// sizes of grey text stood on one page
pub fn caption(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().text_sm().text_color(p.muted).child(text.into())
}

/// Small meta text, like a page number or "Always shown", smaller then a caption.
pub fn meta(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().text_xs().text_color(p.muted).child(text.into())
}

/// An empty page: a big muted icon over a short line, in the middle. The same on
/// every page, To Do and Org had a bare grey line at the top before.
pub fn empty_state(
    icon: gpui_kit::assets::IconName,
    text: impl Into<SharedString>,
    p: &Palette,
) -> Div {
    gpui_kit::component::v_flex()
        .w_full()
        .min_h(px(PAGE_LOADING_H))
        .items_center()
        .justify_center()
        .gap_3()
        .child(
            div()
                .size(px(56.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .text_color(p.muted)
                .child(gpui_kit::component::Icon::new(icon).size(px(26.))),
        )
        .child(
            div()
                .max_w(crate::theme::spx(420.))
                .text_center()
                .text_sm()
                .text_color(p.muted)
                .child(text.into()),
        )
}

/// A menu of folders, categories or accounts: those lists grow with the mailbox, so
/// it scrolls instead of running off the window.
pub fn long_menu(
    m: gpui_kit::component::menu::PopupMenu,
) -> gpui_kit::component::menu::PopupMenu {
    m.max_h(px(LONG_MENU_H)).scrollable(true)
}

const LONG_MENU_H: f32 = 420.;

/// A spinner with what is going on, for a page that loads.
pub fn busy(text: impl Into<gpui::SharedString>, p: &Palette) -> gpui::Div {
    use gpui_kit::component::Sizable as _;
    gpui_kit::component::h_flex()
        .gap_2()
        .items_center()
        .child(
            gpui_kit::component::spinner::Spinner::new()
                .color(p.accent)
                .small(),
        )
        .child(div().text_sm().text_color(p.muted).child(text.into()))
}

/// The app logo at 256 px, sharp at a bigger size (lock screen, loading pages), also hidpi.
/// one breath of the glow
const GLOW_BREATH_MS: u64 = 3200;
/// the glow when it stands still
const GLOW_STILL: f32 = 0.3;

/// How long the glow behind a logo breathes. Not for ever: each step draws the window
/// again, in software rendering that cost 40% cpu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glow {
    /// an other number starts it again
    pub run: usize,
    /// 0: no movement
    pub breaths: u16,
}

impl Glow {
    /// a few breaths when it comes up
    pub const SHORT: Self = Self { run: 0, breaths: 3 };
    /// some two minutes, for who looks at it
    const LONG: u16 = 40;

    /// The window came to the front or went to the back.
    pub fn after(self, active: bool, software: bool) -> Self {
        let breaths = match (active, software) {
            (false, _) => 0,
            (true, true) => Self::SHORT.breaths,
            (true, false) => Self::LONG,
        };
        Self { run: self.run.wrapping_add(1), breaths }
    }
}

/// The logo with a soft glow in the theme colour behind it, that breathes and then stays.
pub fn glowing_logo(id: &'static str, size: f32, glow: gpui::Hsla, how: Glow) -> impl IntoElement {
    use gpui::{Animation, AnimationExt as _, BoxShadow, point};
    let breath = gpui::pulsating_between(0.05, 0.6);
    let breaths = f32::from(how.breaths);
    let lit = move |d: gpui::Div, a: f32| {
        d.shadow(vec![BoxShadow {
            color: glow.opacity(a),
            offset: point(px(0.), px(0.)),
            blur_radius: px(size * 0.5),
            spread_radius: px(size * 0.04),
            inset: false,
        }])
    };
    let halo = div()
        .absolute()
        .top_0()
        .left_0()
        .size(px(size))
        .rounded_full();
    let halo = if how.breaths == 0 {
        lit(halo, GLOW_STILL).into_any_element()
    } else {
        halo.with_animation(
            (id, how.run),
            // one run of some breaths, not repeat(): after that no frames anymore
            Animation::new(std::time::Duration::from_millis(GLOW_BREATH_MS * u64::from(how.breaths)))
                .with_easing(move |t| if t >= 1. { GLOW_STILL } else { breath((t * breaths).fract()) })
                .with_max_fps(15.),
            lit,
        )
        .into_any_element()
    };
    div()
        .relative()
        .size(px(size))
        .child(halo)
        .child(gpui::img(app_logo()).size(px(size)))
}

pub fn app_logo() -> std::sync::Arc<gpui::Image> {
    static LOGO: std::sync::LazyLock<std::sync::Arc<gpui::Image>> =
        std::sync::LazyLock::new(|| {
            std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../../../assets/icons/kopermail-256.png").to_vec(),
            ))
        });
    LOGO.clone()
}

/// the logo of a page that loads
const PAGE_LOGO: f32 = 56.;
/// the room a loading page takes, so its middle is about the middle of the screen
const PAGE_LOADING_H: f32 = 420.;

/// A whole page that waits for the server: the logo with the spinner under it, in the middle.
pub fn page_busy(text: impl Into<gpui::SharedString>, p: &Palette) -> gpui::Div {
    gpui_kit::component::v_flex()
        .w_full()
        .min_h(gpui::px(PAGE_LOADING_H))
        .items_center()
        .justify_center()
        .gap_4()
        .child(gpui::img(app_logo()).size(gpui::px(PAGE_LOGO)))
        .child(busy(text, p))
}

/// A measured size, shared between the render and the paint of one element.
pub type SizeCell = std::rc::Rc<std::cell::Cell<(f32, f32)>>;

/// An empty layer over its parent (that must be `relative`) that keeps the size of the
/// parent in `cell`. A changed size draws the view again, so a render can use it the
/// next frame without lagging behind.
pub fn size_probe<V: 'static>(cell: SizeCell, owner: gpui::WeakEntity<V>) -> gpui::Canvas<()> {
    gpui::canvas(
        move |bounds, _, cx| {
            let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let old = cell.replace(now);
            if (old.0 - now.0).abs() > 0.5 || (old.1 - now.1).abs() > 0.5 {
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |_, cx| cx.notify());
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::middle_ellipsis;

    #[test]
    fn long_paths_are_cut_in_the_middle() {
        assert_eq!(middle_ellipsis("/usr/bin/edge", 40), "/usr/bin/edge");
        let cut = middle_ellipsis("/home/someone/.local/share/kopermail/profile-default", 20);
        assert_eq!(cut.chars().count(), 20);
        assert!(cut.starts_with("/home/som"));
        assert!(cut.ends_with("default"));
        assert!(cut.contains('…'));
        // multi byte letters do not panic
        assert_eq!(middle_ellipsis("ééééééééééé", 5).chars().count(), 5);
        assert_eq!(middle_ellipsis("abc", 2), "abc");
    }
}
