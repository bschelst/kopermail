// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Ribbon like the new Outlook: tabs on top, one line of grouped buttons below, groups
//! split by a thin line. Used by the main window and the compose window.

use gpui::{
    AnyElement, Div, ElementId, FontWeight, ParentElement, SharedString, Stateful, Styled, div,
    prelude::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};

use crate::theme::Palette;

/// the big ribbon box with its border, as high as Home with three rows of small buttons
const BIG_STRIP_H: f32 = 107.;

/// One tab title. The caller adds the click.
pub fn tab(
    id: impl Into<ElementId>,
    label: &'static str,
    active: bool,
    p: &Palette,
) -> Stateful<Div> {
    let hover = p.raised;
    div()
        .id(id)
        .px_3()
        .pt_1p5()
        .pb_1()
        .cursor_pointer()
        .border_b_2()
        .border_color(if active {
            p.accent
        } else {
            gpui::transparent_black()
        })
        .text_color(if active { p.text } else { p.muted })
        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
        .hover(move |s| s.bg(hover))
        .child(label)
}

/// height of the tab row, the meeting panel opens right under it
pub const TAB_ROW_H: f32 = 40.;

/// The row of tabs.
pub fn tabs(p: &Palette) -> Div {
    h_flex()
        .flex_none()
        .h(crate::theme::spx(TAB_ROW_H))
        .items_center()
        .gap_1()
        .px_2()
        .text_sm()
        .border_b_1()
        .border_color(p.border)
}

/// The one-line ribbon under the tabs: a rounded strip like in outlook.
/// A narrow window: ribbon buttons show only their icon, the name is in the tooltip.
/// Set by the window that draws the ribbon, before it builds the buttons.
static COMPACT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// below this window width (logical px) the ribbon buttons lose their labels
pub const COMPACT_BELOW: f32 = 1600.;

pub fn set_compact(on: bool) {
    COMPACT.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_compact() -> bool {
    COMPACT.load(std::sync::atomic::Ordering::Relaxed)
}

/// window width in logical px, as f32 bits. The mail ribbon fits its groups with it.
static WIDTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_width(w: f32) {
    WIDTH.store(w.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn width() -> f32 {
    f32::from_bits(WIDTH.load(std::sync::atomic::Ordering::Relaxed))
}

thread_local! {
    /// the ribbon labels as the font draws them: (label, small text) to px
    static TEXT_W: std::cell::RefCell<std::collections::HashMap<(String, bool), f32>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// the rem the widths were measured with
    static TEXT_REM: std::cell::Cell<f32> = const { std::cell::Cell::new(0.) };
}

/// Measure the labels with the font of the window, once per label (the window draws
/// the ribbon right after). `xs`: the text under a big button, else a small button.
pub fn measure_labels(window: &gpui::Window, labels: &[&str]) {
    let style = window.text_style();
    let font = style.font();
    let rem = window.rem_size();
    // an other text size: the old widths are wrong
    if TEXT_REM.with(|r| r.replace(f32::from(rem))) != f32::from(rem) {
        TEXT_W.with(|c| c.borrow_mut().clear());
    }
    TEXT_W.with(|cache| {
        let mut cache = cache.borrow_mut();
        for xs in [true, false] {
            // text_xs and text_sm of the theme
            let size = rem * if xs { 0.75 } else { 0.875 };
            for l in labels {
                if l.is_empty() || cache.contains_key(&((*l).to_owned(), xs)) {
                    continue;
                }
                let run = gpui::TextRun {
                    len: l.len(),
                    font: font.clone(),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from((*l).to_owned()),
                    size,
                    &[run],
                    None,
                );
                cache.insert(((*l).to_owned(), xs), f32::from(shaped.width));
            }
        }
    });
}

/// The width of a label: measured when it was, else a guess from its letters.
fn text_w(label: &str, xs: bool) -> f32 {
    TEXT_W
        .with(|c| c.borrow().get(&(label.to_owned(), xs)).copied())
        .unwrap_or_else(|| (if xs { 6.5 } else { 7. }) * label.chars().count() as f32)
}

/// Width of a small ribbon button: padding, icon, gap, label (or not), the caret.
pub fn est_button(label: &str, caret: bool, labeled: bool) -> f32 {
    let scale = crate::theme::text_scale();
    let base = if labeled {
        // px_2 both sides, the 16 px icon and the 4 px gap
        (16. + 16. + 4.) * scale + text_w(label, false)
    } else {
        28. * scale
    };
    base + if caret { 14. * scale } else { 0. }
}

/// Width of a big button: the wider of icon and its name under it.
pub fn est_large(label: &str, caret: bool) -> f32 {
    let scale = crate::theme::text_scale();
    16. * scale + text_w(label, true).max(28.) + if caret { 14. * scale } else { 0. }
}

/// A group: its buttons side by side, the gaps and the line after it.
pub fn est_group(buttons: &[f32]) -> f32 {
    let scale = crate::theme::text_scale();
    let gaps = 4. * buttons.len().saturating_sub(1) as f32;
    buttons.iter().sum::<f32>() + (gaps + 14.) * scale
}

/// How many groups from the left fit in `avail`, the rest goes in the "..." menu.
/// The first one stays always.
pub fn fit_count(widths: &[f32], avail: f32) -> usize {
    let mut used = 0.;
    for (i, w) in widths.iter().enumerate() {
        used += w + 4.;
        if used > avail {
            return i.max(1).min(widths.len());
        }
    }
    widths.len()
}

/// The line ribbon: how many groups from the left keep their labels, the groups after
/// them show only icons. `groups` has per group (with labels, only icons).
pub fn labeled_groups(groups: &[(f32, f32)], avail: f32) -> usize {
    (0..=groups.len())
        .rev()
        .find(|&k| {
            let with: f32 = groups[..k].iter().map(|g| g.0).sum();
            let without: f32 = groups[k..].iter().map(|g| g.1).sum();
            with + without <= avail
        })
        .unwrap_or(0)
}

pub fn strip(p: &Palette) -> Div {
    h_flex()
        // one line always, a narrow window gets icon buttons instead of a second row
        .overflow_hidden()
        .mx_2()
        .my_1p5()
        .px_2()
        .py_1()
        .gap_1()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
}

/// The strip of the mail window: its parts can wrap to a second line, they have long
/// labels (check boxes) that have no icon only form.
pub fn strip_wrap(p: &Palette) -> Div {
    h_flex()
        .mx_2()
        .my_1p5()
        .px_2()
        .py_1()
        .gap_1()
        .flex_wrap()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
}

/// The buttons of a group loose in a wrapping strip, a thin line after the last one.
/// So a strip fills up button by button, not a whole group at once to the next row.
pub fn flat(items: Vec<AnyElement>, p: &Palette) -> Vec<AnyElement> {
    let mut out = items;
    out.push(
        div()
            .h(gpui::px(20.))
            .w(gpui::px(1.))
            .mx_1()
            .bg(p.border)
            .into_any_element(),
    );
    out
}

/// A group of buttons, a thin line after it.
pub fn group(items: Vec<AnyElement>, p: &Palette) -> Div {
    h_flex()
        .gap_1()
        .items_center()
        .pr_2()
        .mr_1()
        .border_r_1()
        .border_color(p.border)
        .children(items)
}

/// Icon and label, like most ribbon buttons.
pub fn button(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Button {
    let label: SharedString = label.into();
    let b = Button::new(id).icon(icon).small().ghost();
    let tip = crate::tips::tip(&label);
    if COMPACT.load(std::sync::atomic::Ordering::Relaxed) {
        // only the icon, the name goes in the tooltip with the help
        let text = match tip {
            Some(t) => format!("{label}: {t}"),
            None => label.to_string(),
        };
        // as wide as its content: an icon button is a fixed square, a menu caret in it
        // was squeezed to a stray tick next to the icon
        return b.tooltip(text).w_auto().px_1().gap_0p5();
    }
    // a short help on hover for every ribbon button that has one
    let b = match tip {
        Some(t) => b.tooltip(t),
        None => b,
    };
    b.label(label)
}

/// Only an icon, the name shows as tooltip (bold, italic, lists...).
pub fn icon(
    id: impl Into<ElementId>,
    icon: IconName,
    tip: impl Into<SharedString>,
    on: bool,
) -> Button {
    let b = Button::new(id).icon(icon).small().tooltip(tip);
    if on { b.primary() } else { b.ghost() }
}

/// The big ribbon of the main window: large buttons with the name under the icon, the
/// small ones in columns of three, a group name at the bottom. Set per frame like COMPACT.
static BIG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_big(on: bool) {
    BIG.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_big() -> bool {
    BIG.load(std::sync::atomic::Ordering::Relaxed)
}

/// A big button in the big ribbon, the normal one in the line ribbon.
pub fn sized(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    big: bool,
) -> Button {
    if big && is_big() {
        large(id, icon, label)
    } else {
        button(id, icon, label)
    }
}

/// Icon on top, the name under it, like Delete and Archive in outlook.
pub fn large(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Button {
    let label: SharedString = label.into();
    let tip = crate::tips::tip(&label);
    let b = Button::new(id).ghost().h(crate::theme::spx(64.)).px_2().child(
        v_flex()
            .items_center()
            .gap_1()
            .child(Icon::new(icon).size(gpui::px(24.)))
            .child(div().text_xs().whitespace_nowrap().child(label)),
    );
    match tip {
        Some(t) => b.tooltip(t),
        None => b,
    }
}

/// The strip of the big ribbon: groups side by side, all as high as the highest.
pub fn big_strip(p: &Palette) -> Div {
    h_flex()
        // every tab the same height: the Message tab of a new mail has only two rows of
        // small buttons and was 12 px lower, the mail jumped by switching to Insert
        .min_h(crate::theme::spx(BIG_STRIP_H))
        .overflow_hidden()
        .mx_2()
        .my_1p5()
        .px_1()
        .py_1()
        .gap_1()
        .items_stretch()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
}

/// One group of the big ribbon: the big buttons, then the small ones three high, the
/// group name centered under it all.
pub fn big_group(
    name: &'static str,
    big: Vec<AnyElement>,
    small: Vec<AnyElement>,
    p: &Palette,
) -> Div {
    group_with(name, big, small, Vec::new(), p)
}

/// Like big_group, the big buttons after the small ones (Respond: Reply... then Meeting).
pub fn big_group_after(
    name: &'static str,
    small: Vec<AnyElement>,
    big: Vec<AnyElement>,
    p: &Palette,
) -> Div {
    group_with(name, Vec::new(), small, big, p)
}

fn group_with(
    name: &'static str,
    big: Vec<AnyElement>,
    small: Vec<AnyElement>,
    after: Vec<AnyElement>,
    p: &Palette,
) -> Div {
    let mut row = h_flex().gap_0p5().items_center().flex_1().children(big);
    let mut small = small.into_iter().peekable();
    while small.peek().is_some() {
        let col: Vec<AnyElement> = small.by_ref().take(3).collect();
        row = row.child(v_flex().gap_0p5().items_start().children(col));
    }
    let row = row.children(after);
    v_flex()
        .flex_none()
        .px_1()
        .pr_2()
        .border_r_1()
        .border_color(p.border)
        .child(row)
        .child(
            div()
                .pt_0p5()
                .text_xs()
                .text_color(p.muted)
                .text_center()
                .child(name),
        )
}

/// A group of the big ribbon in rows, like Text in outlook: font and size on top, bold,
/// italic... under it. The group name centered at the bottom.
pub fn rows_group(name: &'static str, rows: Vec<Vec<AnyElement>>, p: &Palette) -> Div {
    let mut col = v_flex().gap_1().flex_1().justify_center();
    for r in rows {
        col = col.child(h_flex().gap_0p5().items_center().children(r));
    }
    v_flex()
        .flex_none()
        .px_1()
        .pr_2()
        .border_r_1()
        .border_color(p.border)
        .child(col)
        .child(
            div()
                .pt_0p5()
                .text_xs()
                .text_color(p.muted)
                .text_center()
                .child(name),
        )
}

/// One group of a page ribbon: its name, the big buttons, the small ones.
pub type PageGroup = (&'static str, Vec<AnyElement>, Vec<AnyElement>);

/// The strip of a page from its groups: big with the names under it, or one line,
/// like the mail ribbon does. Empty groups are left out.
pub fn page_strip(groups: Vec<PageGroup>, p: &Palette) -> Div {
    let groups = groups
        .into_iter()
        .filter(|(_, big, small)| !big.is_empty() || !small.is_empty());
    if is_big() {
        return groups.fold(big_strip(p), |s, (name, big, small)| {
            s.child(big_group(name, big, small, p))
        });
    }
    groups.fold(strip(p), |s, (_, big, small)| {
        let mut items = big;
        items.extend(small);
        s.child(group(items, p))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_that_do_not_fit_go_from_the_right() {
        let w = [100., 200., 150.];
        assert_eq!(fit_count(&w, 1000.), 3);
        assert_eq!(fit_count(&w, 320.), 2);
        assert_eq!(fit_count(&w, 150.), 1);
        // the first one stays, also in a tiny window
        assert_eq!(fit_count(&w, 10.), 1);
        assert_eq!(fit_count(&[], 10.), 0);
    }

    #[test]
    fn labels_go_group_by_group_from_the_right() {
        let g = [(100., 30.), (200., 60.), (150., 40.)];
        assert_eq!(labeled_groups(&g, 1000.), 3);
        // 100 + 200 + 40 fits, all three labeled not
        assert_eq!(labeled_groups(&g, 340.), 2);
        assert_eq!(labeled_groups(&g, 200.), 1);
        assert_eq!(labeled_groups(&g, 50.), 0);
    }

    #[test]
    fn a_label_makes_a_button_wider() {
        assert!(est_button("Reply all", false, true) > est_button("Reply all", false, false));
        assert!(est_button("Move", true, true) > est_button("Move", false, true));
        assert!(est_large("Quick steps", true) > est_large("Sync", false));
    }
}
