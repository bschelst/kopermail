// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The opened .pst files in the folder pane, under the accounts: "PST: <name>" with its
//! folder tree, a button to copy folders into the account and one to close the file.

use std::collections::HashSet;

use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};

use crate::pst::PstFile;
use crate::state::Shell;
use crate::theme::Palette;

const INDENT: f32 = 14.;
const ARROW: f32 = 18.;

fn arrow_slot() -> gpui::Div {
    div().w(px(ARROW)).h(px(ARROW)).flex_none().flex().items_center().justify_center()
}

impl Shell {
    /// One section per opened file, nothing when none is open.
    pub(crate) fn pst_sections(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.pst
            .files
            .iter()
            .enumerate()
            .filter_map(|(slot, f)| f.as_ref().map(|f| self.pst_section(slot, f, p, cx)))
            .collect()
    }

    fn pst_head(&self, slot: usize, f: &PstFile, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let hover = p.raised;
        let button = |id: &'static str, icon: IconName| {
            arrow_slot().id((id, slot)).rounded_sm().cursor_pointer().text_color(p.muted).hover(move |s| s.bg(hover)).child(icon)
        };
        h_flex()
            .id(("pst-head", slot))
            .gap_1()
            .pl(px(8.))
            .pr_2()
            .py_0p5()
            .mt_2()
            .cursor_pointer()
            .text_color(p.text)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_pst_file(slot, cx)))
            .child(arrow_slot().text_color(p.muted).child(if f.open { IconName::ChevronDown } else { IconName::ChevronRight }))
            .child(div().flex_none().text_color(p.muted).child(IconName::Box))
            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(format!("PST: {}", f.name))))
            .child(
                button("pst-import", IconName::FolderInput)
                    .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Import into account...").build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_pst_import(slot, cx);
                    })),
            )
            .child(
                button("pst-close", IconName::Close)
                    .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Close the data file").build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_pst(slot, cx);
                    })),
            )
    }

    fn pst_section(&self, slot: usize, f: &PstFile, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut col = v_flex().child(self.pst_head(slot, f, p, cx));
        if !f.open {
            return col.into_any_element();
        }
        if f.tree.is_empty() {
            col = col.child(div().pl(px(8. + INDENT + ARROW)).py_0p5().text_xs().text_color(p.muted).child("No folders in this file."));
        }
        let parents: HashSet<&str> = f.tree.iter().filter_map(|t| t.parent_id.as_deref()).collect();
        let hover = p.raised;
        let rows = super::folders::tree(&f.tree);
        let mut hidden_below: Option<usize> = None;
        for (i, (depth, folder)) in rows.iter().enumerate() {
            if let Some(d) = hidden_below {
                if *depth > d {
                    continue;
                }
                hidden_below = None;
            }
            let nid = pstmail::parse_id(&folder.id).map(|id| match id {
                pstmail::PstId::Folder { nid, .. } | pstmail::PstId::Mail { nid, .. } => nid,
            });
            let expanded = nid.is_some_and(|n| f.expanded.contains(&n));
            if !expanded {
                hidden_below = Some(*depth);
            }
            let selected = self.search_results.is_none() && self.selected_folder.as_deref() == Some(folder.id.as_str());
            let (id, toggle_id) = (folder.id.clone(), folder.id.clone());
            let arrow = if parents.contains(folder.id.as_str()) {
                arrow_slot()
                    .id(("pst-fold", slot * 100_000 + i))
                    .rounded_sm()
                    .cursor_pointer()
                    .text_color(p.muted)
                    .hover(move |s| s.bg(hover))
                    .child(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_pst_folder(&toggle_id, cx);
                    }))
                    .into_any_element()
            } else {
                arrow_slot().into_any_element()
            };
            let mut row = div()
                .id(("pst-folder", slot * 100_000 + i))
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .pl(px(8. + INDENT * (*depth as f32 + 1.)))
                .pr_4()
                .py_0p5()
                .border_l_2()
                .border_color(if selected { p.accent } else { gpui::transparent_black() })
                .when(selected, |d| d.bg(p.selected))
                .text_color(if selected { p.text } else { p.muted })
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| this.open_pst_folder(id.clone(), cx)))
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .child(arrow)
                        .child(div().flex_none().child(IconName::Folder))
                        .child(div().truncate().child(SharedString::from(folder.name.clone()))),
                );
            if folder.total > 0 {
                row = row.child(div().flex_none().text_xs().text_color(p.muted).child(folder.total.to_string()));
            }
            col = col.child(row);
        }
        col.into_any_element()
    }
}
