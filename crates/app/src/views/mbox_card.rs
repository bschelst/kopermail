// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The small card of a running .mbox export, bottom right: how far, Stop, Close.

use lang::tr;
use std::sync::atomic::Ordering::Relaxed;

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

const CARD_W: f32 = 380.;

impl Shell {
    pub(crate) fn mbox_card_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let job = self.mbox_job.as_ref()?;
        let c = &job.counts;
        let (done, skipped) = (c.done.load(Relaxed), c.skipped.load(Relaxed));
        // the folder counts are what the server said, the real number can be more
        let total = c.total.load(Relaxed).max(done).max(1);
        let running = job.running();
        let failed = job.result.as_ref().is_some_and(|(_, f)| *f);
        let line = match &job.result {
            Some((text, _)) => text.clone(),
            None if skipped > 0 => tr!("{done} of about {total} mails, {skipped} skipped", done = done, total = total, skipped = skipped),
            None => tr!("{done} of about {total} mails", done = done, total = total),
        };
        let part = if running { done as f32 / total as f32 } else { 1. };
        let bar = div()
            .h(px(6.))
            .w_full()
            .rounded_full()
            .bg(p.raised)
            .child(div().h_full().rounded_full().bg(if failed { p.danger } else { p.accent }).w(gpui::relative(part.clamp(0., 1.))));
        let card = v_flex()
            .id("mbox-card")
            .w(crate::theme::spx(CARD_W))
            .gap_2()
            .p_3()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .shadow_md()
            // after the end the title said still "Exporting ...", now it says how it ended
            .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).truncate().child(SharedString::from(
                match (running, failed) {
                    (true, _) => job.title.clone(),
                    (false, false) => tr!("Finished").to_owned(),
                    (false, true) => tr!("Not finished").to_owned(),
                },
            )))
            .child(bar)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if failed { p.danger } else { p.muted })
                            .child(SharedString::from(line)),
                    )
                    .child(
                        Button::new("mbox-stop")
                            .label(if running { tr!("Stop") } else { tr!("Close") })
                            .small()
                            .outline()
                            .on_click(cx.listener(|s, _, _, cx| s.mbox_stop_or_close(cx))),
                    ),
            )
            .when(running, |d| d.child(div().text_xs().text_color(p.muted).child(tr!("Stop deletes the unfinished file"))));
        Some(
            div()
                .absolute()
                .bottom(px(44.))
                .right(px(16.))
                .child(card)
                .into_any_element(),
        )
    }
}
