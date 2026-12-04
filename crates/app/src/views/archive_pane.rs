// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The "In-Place Archive" node under a microsoft 365 account in the folder pane. Its
//! folders come when it is opened, sub folders when their arrow is clicked.

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;

use crate::state::Shell;
use crate::theme::Palette;

const INDENT: f32 = 14.;
const ARROW: f32 = 18.;

fn arrow_slot() -> gpui::Div {
    div()
        .w(px(ARROW))
        .h(px(ARROW))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
}

impl Shell {
    /// The archive node and its open folders. None when the account has no archive
    /// (or it is personal outlook.com, the archive api is not there).
    pub(crate) fn archive_section(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.kind_of(&self.active_id) == settings::AccountKind::Personal {
            return None;
        }
        self.archive_id()?;
        let open = self.archive.open;
        let hover = p.raised;
        let head = h_flex()
            .id("archive-head")
            .gap_1()
            .pl(px(24.))
            .pr_4()
            .py_0p5()
            .mt_1()
            .cursor_pointer()
            .text_color(p.text)
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_archive(cx)))
            .child(arrow_slot().text_color(p.muted).child(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(
                div()
                    .flex_none()
                    .text_color(p.muted)
                    .child(IconName::Archive),
            )
            .child(div().truncate().child("In-Place Archive"));
        let mut col = gpui_kit::component::v_flex().child(head);
        if !open {
            return Some(col.into_any_element());
        }
        let tree = self.archive.trees.get(&self.active_id);
        let note = |t: String| {
            div()
                .pl(px(24. + INDENT + ARROW))
                .pr_4()
                .py_0p5()
                .text_xs()
                .text_color(p.muted)
                .child(t)
        };
        let Some(tree) = tree else {
            return Some(col.child(note("Loading...".into())).into_any_element());
        };
        if let Some(e) = &tree.error {
            col = col.child(note(e.clone()));
        }
        if tree.loading.contains("") {
            col = col.child(note("Loading the folders...".into()));
        } else if tree.folders.is_empty() && tree.error.is_none() {
            col = col.child(note("No folders in the archive.".into()));
        }
        let rows = super::folders::tree(&tree.folders);
        // children only under an opened folder
        let mut hidden_below: Option<usize> = None;
        for (i, (depth, f)) in rows.iter().enumerate() {
            if let Some(d) = hidden_below {
                if *depth > d {
                    continue;
                }
                hidden_below = None;
            }
            let expanded = tree.expanded.contains(&f.id);
            if !expanded {
                hidden_below = Some(*depth);
            }
            let has_kids = tree.kids.get(&f.id).copied().unwrap_or(0) > 0;
            let selected = self.search_results.is_none()
                && self.selected_folder.as_deref() == Some(f.id.as_str());
            let (id, toggle_id) = (f.id.clone(), f.id.clone());
            let arrow = if has_kids {
                arrow_slot()
                    .id(("archive-fold", i))
                    .rounded_sm()
                    .cursor_pointer()
                    .text_color(p.muted)
                    .hover(move |s| s.bg(hover))
                    .child(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_archive_folder(toggle_id.clone(), cx);
                    }))
                    .into_any_element()
            } else {
                arrow_slot().into_any_element()
            };
            let mut row = div()
                .id(("archive-folder", i))
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .pl(px(24. + INDENT * (*depth as f32 + 1.)))
                .pr_4()
                .py_0p5()
                .border_l_2()
                .border_color(if selected {
                    p.accent
                } else {
                    gpui::transparent_black()
                })
                .when(selected, |d| d.bg(p.selected))
                .text_color(if selected { p.text } else { p.muted })
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_archive_folder(id.clone(), cx);
                }))
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .child(arrow)
                        .child(div().flex_none().child(IconName::Folder))
                        .child(div().truncate().child(SharedString::from(f.name.clone()))),
                );
            if f.total > 0 {
                row = row.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(p.muted)
                        .child(f.total.to_string()),
                );
            }
            col = col.child(row);
            if expanded && tree.loading.contains(&f.id) {
                col = col.child(
                    note("Loading...".into()).pl(px(24. + INDENT * (*depth as f32 + 2.) + ARROW)),
                );
            }
        }
        Some(col.into_any_element())
    }
}
