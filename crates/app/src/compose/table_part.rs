// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Table button of the ribbon: a grid to pick the size with the mouse, like
//! outlook, and "Insert table..." for a size typed in.

use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::ComposeView;
use crate::ribbon;
use crate::theme::Palette;

/// rows and columns of the hover grid
const PICK: usize = 8;
const SQUARE: f32 = 16.;

/// Rows and columns from what was typed, or what is wrong with it.
pub(super) fn parse_size(rows: &str, cols: &str) -> Result<(usize, usize), String> {
    let r: usize = rows
        .trim()
        .parse()
        .map_err(|_| "Rows must be a number".to_string())?;
    let c: usize = cols
        .trim()
        .parse()
        .map_err(|_| "Columns must be a number".to_string())?;
    if !(1..=richtext::MAX_ROWS).contains(&r) {
        return Err(format!("Rows must be 1 to {}", richtext::MAX_ROWS));
    }
    if !(1..=richtext::MAX_COLS).contains(&c) {
        return Err(format!("Columns must be 1 to {}", richtext::MAX_COLS));
    }
    Ok((r, c))
}

impl ComposeView {
    /// The table into the text, the caret goes in its first cell.
    fn put_table(&mut self, rows: usize, cols: usize, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let ok = self.editor.update(cx, |e, cx| e.insert_table(rows, cols, cx));
        if ok {
            self.error = None;
            self.show_table_form = false;
        } else {
            self.error = Some("A table can not go inside a table".into());
        }
        let f = self.editor.read(cx).focus.clone();
        window.focus(&f, cx);
        cx.notify();
    }

    pub(super) fn table_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let p = crate::theme::palette(cx);
        let hover = self.table_hover.clone();
        Popover::new("rb-table-pop")
            .trigger(
                ribbon::sized("rb-table", IconName::Table, "Table", true)
                    .tooltip("Insert a table")
                    .dropdown_caret(true),
            )
            .content(move |_, _, cx| {
                let pop = cx.entity().downgrade();
                let (hr, hc) = hover.get();
                let label: SharedString = if hr == 0 {
                    "Insert table".into()
                } else {
                    format!("{hc} x {hr} table").into()
                };
                let mut grid = v_flex().gap(px(2.));
                for r in 1..=PICK {
                    let mut row = h_flex().gap(px(2.));
                    for c in 1..=PICK {
                        let on = r <= hr && c <= hc;
                        let (hover, pop2, view, view2) =
                            (hover.clone(), pop.clone(), view.clone(), view.clone());
                        row = row.child(
                            div()
                                .size(px(SQUARE))
                                .border_1()
                                .border_color(if on { p.accent } else { p.border })
                                .bg(if on { p.selected } else { p.surface })
                                .on_mouse_move(move |_, _, cx| {
                                    if hover.get() != (r, c) {
                                        hover.set((r, c));
                                        // the popover content is drawn with the compose view
                                        let _ = view2.update(cx, |_, cx| cx.notify());
                                    }
                                })
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    let _ = pop2.update(cx, |s, cx| s.dismiss(window, cx));
                                    let _ = view.update(cx, |v, cx| v.put_table(r, c, window, cx));
                                }),
                        );
                    }
                    grid = grid.child(row);
                }
                let form = view.clone();
                let pop3 = pop.clone();
                v_flex()
                    .gap_2()
                    .p_1()
                    .child(div().text_sm().text_color(p.muted).child(label))
                    .child(grid)
                    .child(
                        Button::new("rb-table-form")
                            .icon(IconName::Grid3x3)
                            .label("Insert table...")
                            .small()
                            .ghost()
                            .on_click(move |_, window, cx| {
                                let _ = pop3.update(cx, |s, cx| s.dismiss(window, cx));
                                let _ = form.update(cx, |v, cx| {
                                    v.show_table_form = true;
                                    cx.notify();
                                });
                            }),
                    )
            })
            .into_any_element()
    }

    /// The row with Rows and Columns under the ribbon, from "Insert table...".
    pub(super) fn table_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .child(div().text_sm().text_color(p.muted).child("Table: rows"))
            .child(div().w(crate::theme::spx(70.)).child(Input::new(&self.table_rows).small()))
            .child(div().text_sm().text_color(p.muted).child("columns"))
            .child(div().w(crate::theme::spx(70.)).child(Input::new(&self.table_cols).small()))
            .child(
                Button::new("table-form-insert")
                    .label("Insert")
                    .small()
                    .primary()
                    .on_click(cx.listener(|v, _, window, cx| {
                        let rows = v.table_rows.read(cx).value().to_string();
                        let cols = v.table_cols.read(cx).value().to_string();
                        match parse_size(&rows, &cols) {
                            Ok((r, c)) => v.put_table(r, c, window, cx),
                            Err(e) => {
                                v.error = Some(e);
                                cx.notify();
                            }
                        }
                    })),
            )
            .child(
                Button::new("table-form-cancel")
                    .label("Cancel")
                    .small()
                    .ghost()
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.show_table_form = false;
                        cx.notify();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_size_is_checked() {
        assert_eq!(parse_size(" 3 ", "4"), Ok((3, 4)));
        assert_eq!(parse_size("200", "20"), Ok((200, 20)));
        assert!(parse_size("0", "2").is_err());
        assert!(parse_size("201", "2").is_err());
        assert!(parse_size("2", "21").is_err());
        assert!(parse_size("two", "2").is_err());
        assert!(parse_size("-1", "2").is_err());
        assert!(parse_size("", "").is_err());
    }
}
