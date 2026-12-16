// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The popup of the .pst jobs: pick the folders to export, or the folders of an opened
//! .pst and the folder of the account to copy them into. While the job runs it shows how
//! far it is, with Stop.

use std::sync::atomic::Ordering::Relaxed;

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use outlook_core::Folder;

use crate::pst::{DialogKind, Job};
use crate::state::Shell;
use crate::theme::Palette;

const CARD_W: f32 = 620.;
/// a list of folders scrolls from this height on
const LIST_H: f32 = 300.;

/// A list of folders with a checkbox each, indented like the tree, scrolls on its own.
fn pick_list(id: &'static str, folders: &[Folder], picked: &std::collections::HashSet<String>, p: &Palette, cx: &mut Context<Shell>) -> impl gpui::IntoElement {
    let mut col = v_flex().py_1();
    for (i, (depth, f)) in super::folders::tree(folders).into_iter().enumerate() {
        let fid = f.id.clone();
        let label = if f.total > 0 { format!("{}  ({})", f.name, f.total) } else { f.name.clone() };
        col = col.child(
            div().pl(px(10. + 16. * depth as f32)).pr_2().py_0p5().child(
                Checkbox::new((id, i))
                    .label(SharedString::from(label))
                    .checked(picked.contains(&f.id))
                    .on_click(cx.listener(move |this, _: &bool, _, cx| this.pst_toggle_pick(fid.clone(), cx))),
            ),
        );
    }
    div().id(id).max_h(px(LIST_H)).border_1().border_color(p.border).rounded_md().overflow_y_scrollbar().child(col)
}

/// The folders of the account to copy into: one is picked, like a radio list.
fn target_list(folders: &[Folder], target: Option<&str>, p: &Palette, cx: &mut Context<Shell>) -> impl gpui::IntoElement {
    let mut col = v_flex().py_1();
    let hover = p.raised;
    for (i, (depth, f)) in super::folders::tree(folders).into_iter().enumerate() {
        let on = target == Some(f.id.as_str());
        let fid = f.id.clone();
        col = col.child(
            div()
                .id(("pst-target", i))
                .pl(px(10. + 16. * depth as f32))
                .pr_2()
                .py_0p5()
                .cursor_pointer()
                .border_l_2()
                .border_color(if on { p.accent } else { gpui::transparent_black() })
                .when(on, |d| d.bg(p.selected))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| this.pst_set_target(fid.clone(), cx)))
                .child(SharedString::from(f.name.clone())),
        );
    }
    div().id("pst-targets").max_h(px(LIST_H)).border_1().border_color(p.border).rounded_md().overflow_y_scrollbar().child(col)
}

fn progress(job: &Job, p: &Palette) -> impl gpui::IntoElement {
    let (done, total, skipped) = (job.counts.done.load(Relaxed), job.counts.total.load(Relaxed), job.counts.skipped.load(Relaxed));
    // the folder counts are what the server said, the real number can be more
    let total = total.max(done).max(1);
    let part = done as f32 / total as f32;
    let line = match &job.result {
        Some((text, _)) => text.clone(),
        None if skipped > 0 => format!("{done} of about {total} mails, {skipped} left out"),
        None => format!("{done} of about {total} mails"),
    };
    let failed = job.result.as_ref().is_some_and(|(_, f)| *f);
    v_flex()
        .gap_2()
        .child(div().text_sm().child(SharedString::from(job.title.clone())))
        .child(
            div()
                .h(px(8.))
                .w_full()
                .rounded_full()
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .child(div().h_full().rounded_full().bg(if failed { p.danger } else { p.accent }).w(gpui::relative(if job.result.is_some() { 1. } else { part }))),
        )
        .child(div().text_sm().text_color(if failed { p.danger } else { p.muted }).child(SharedString::from(line)))
}

impl Shell {
    pub(crate) fn pst_dialog_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.pst.dialog.as_ref()?;
        let job = self.pst.job.as_ref();
        let running = job.is_some_and(Job::running);
        let (title, about) = match d.kind {
            DialogKind::Export => (
                "Export to an Outlook data file (.pst)".to_owned(),
                format!("Pick folders of {}. Mails, attachments, read and flag state go in the new file.", self.account_name(&self.active_id)),
            ),
            DialogKind::Import { slot } => (
                format!("Import into {}", self.account_name(&self.active_id)),
                format!("Copy folders of {} into one folder of this account. The data file is not changed.", self.pst.file(slot).map(|f| f.name.as_str()).unwrap_or("the data file")),
            ),
        };
        let mut body = v_flex().gap_3().px_6().pb_4();
        if let Some(job) = job {
            body = body.child(progress(job, p));
        } else {
            let picks = match d.kind {
                DialogKind::Export => pick_list("pst-picks", &self.folders, &d.picked, p, cx).into_any_element(),
                DialogKind::Import { slot } => {
                    let tree = self.pst.file(slot).map(|f| f.tree.as_slice()).unwrap_or_default();
                    pick_list("pst-picks", tree, &d.picked, p, cx).into_any_element()
                }
            };
            let all = h_flex()
                .gap_2()
                .child(Button::new("pst-all").label("Select all").ghost().small().on_click(cx.listener(|this, _, _, cx| this.pst_pick_all(true, cx))))
                .child(Button::new("pst-none").label("Select none").ghost().small().on_click(cx.listener(|this, _, _, cx| this.pst_pick_all(false, cx))))
                .child(div().flex_1())
                .child(div().text_xs().text_color(p.muted).child(SharedString::from(format!("{} picked", d.picked.len()))));
            body = body.child(all).child(picks);
            if matches!(d.kind, DialogKind::Import { .. }) {
                body = body
                    .child(div().text_sm().font_weight(gpui::FontWeight::MEDIUM).child("Into this folder"))
                    .child(target_list(&self.folders, d.target.as_deref(), p, cx));
            }
            if let Some(e) = &d.error {
                body = body.child(div().text_sm().text_color(p.danger).child(SharedString::from(e.clone())));
            }
        }
        let go_label = match d.kind {
            DialogKind::Export => "Export...",
            DialogKind::Import { .. } => "Copy",
        };
        let footer = h_flex()
            .px_6()
            .py_3()
            .gap_2()
            .justify_end()
            .bg(p.raised)
            .border_t_1()
            .border_color(p.border)
            .when(running, |f| f.child(div().flex_1().text_xs().text_color(p.muted).child("Stop deletes the unfinished file")))
            .child(
                Button::new("pst-cancel")
                    .outline()
                    .label(if running { "Stop" } else if job.is_some() { "Close" } else { "Cancel" })
                    .min_w(crate::theme::spx(96.))
                    .on_click(cx.listener(|this, _, _, cx| this.pst_dialog_cancel(cx))),
            )
            .when(job.is_none(), |f| {
                f.child(
                    Button::new("pst-go")
                        .label(go_label)
                        .primary()
                        .min_w(crate::theme::spx(96.))
                        .disabled(d.picked.is_empty())
                        .on_click(cx.listener(|this, _, _, cx| this.pst_dialog_go(cx))),
                )
            });
        let card = v_flex()
            .id("pst-card")
            .w(crate::theme::spx(CARD_W))
            .overflow_hidden()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_lg()
            .shadow_xl()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                v_flex()
                    .gap_1()
                    .px_6()
                    .pt_5()
                    .pb_4()
                    .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).child(SharedString::from(title)))
                    .child(div().text_sm().line_height(gpui::relative(1.5)).text_color(p.muted).child(SharedString::from(about))),
            )
            .child(body)
            .child(footer);
        let layer = div().id("pst-layer").absolute().inset_0().bg(gpui::hsla(0., 0., 0., 0.35)).flex().items_center().justify_center().child(card);
        Some(self.modal_keys(layer, crate::modal::Modal::Pst, cx).into_any_element())
    }
}
