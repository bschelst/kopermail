// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The small card at the bottom right while mail is imported: what it does now, a bar
//! by the bytes read, the counts, and Stop (Close when it is over). Not modal, the app
//! can be used while it runs.

use lang::tr;
use std::sync::atomic::Ordering::Relaxed;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::ImportJob;
use crate::state::Shell;
use crate::theme::Palette;

const CARD_W: f32 = 380.;

fn counts_line(job: &ImportJob) -> String {
    let c = &job.counts;
    let (done, skipped, big, dupes) = (
        c.done.load(Relaxed),
        c.skipped.load(Relaxed),
        c.too_big.load(Relaxed),
        c.dupes.load(Relaxed),
    );
    let mut line = tr!("{done} mails in", done = done);
    if skipped + big > 0 {
        line.push_str(&tr!(", {n} skipped", n = skipped + big));
    }
    if dupes > 0 {
        line.push_str(&tr!(", {n} double", n = dupes));
    }
    line
}

impl Shell {
    pub(crate) fn mail_import_layer(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let job = self.mail_import.as_ref()?;
        let running = job.running();
        let failed = job.result.as_ref().is_some_and(|(_, f)| *f);
        let part = if running {
            let (d, t) = (
                job.counts.bytes_done.load(Relaxed),
                job.counts.bytes_total.load(Relaxed).max(1),
            );
            (d as f32 / t as f32).clamp(0., 1.)
        } else {
            1.
        };
        let now = match &job.result {
            Some((text, _)) => text.clone(),
            None => job.current.lock().map(|c| c.clone()).unwrap_or_default(),
        };
        let bar = div()
            .h(px(6.))
            .w_full()
            .rounded_full()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(if failed { p.danger } else { p.accent })
                    .w(gpui::relative(part)),
            );
        let card = v_flex()
            .id("mail-import-card")
            .w(crate::theme::spx(CARD_W))
            .p_4()
            .gap_2()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_lg()
            .shadow_lg()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(SharedString::from(job.title.clone())),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(if failed { p.danger } else { p.muted })
                    .child(SharedString::from(now)),
            )
            .child(bar)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.muted)
                            .child(SharedString::from(counts_line(job))),
                    )
                    .child(
                        Button::new("mail-import-stop")
                            .label(if running { tr!("Stop") } else { tr!("Close") })
                            .small()
                            .outline()
                            .on_click(
                                cx.listener(|this, _, _, cx| this.mail_import_stop_or_close(cx)),
                            ),
                    ),
            );
        Some(
            div()
                .absolute()
                .bottom(px(16.))
                .left(px(16.))
                .child(card)
                .into_any_element(),
        )
    }
}
