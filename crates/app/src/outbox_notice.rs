// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The card of a mail the server refused: it waits in the Local outbox, the card has
//! Open again (back in a compose) and Retry (send it once more as it is).

use gpui::Context;

use crate::state::Shell;

impl Shell {
    /// The address of an account for a notice, the open one too.
    pub(crate) fn notice_address(&self, account: &str) -> String {
        let open = (account == self.active_id)
            .then(|| self.account.as_ref().map(|(_, a)| a.clone()))
            .flatten();
        open.or_else(|| {
            self.others
                .iter()
                .find(|o| o.id == account)
                .map(|o| o.address.clone())
        })
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| {
            if account == self.active_id {
                "this account".into()
            } else {
                "an other account".into()
            }
        })
    }

    /// The refused mails of `account` wait for the server again, from try 0.
    pub(crate) fn retry_refused(&mut self, account: &str, cx: &mut Context<Self>) {
        let mut list = std::mem::take(&mut self.outbox);
        let mut n = 0;
        for q in list.iter_mut().filter(|q| q.account == account && q.refused.is_some()) {
            q.refused = None;
            // the user saw that it may have gone out and wants it sent
            q.draft.maybe_sent = None;
            q.tries = 0;
            n += 1;
        }
        self.outbox = list;
        if n == 0 {
            return;
        }
        tracing::info!("outbox: {n} refused mail(s) of {account} are tried again");
        // the rows get the cleared mark too, so a restart does not bring the refusal back
        self.save_rows_of(account);
        if self.ready_handle(account).is_none() {
            self.notice = Some("Not signed in, the mail waits in the Local outbox for the connection".into());
        } else {
            self.notice = Some("Sending again...".into());
        }
        self.flush_outbox_for(account, cx);
        cx.notify();
    }

    /// --demo-open=outbox-refused: one refused mail of the open account, as after a
    /// send that outlook.com said no to.
    pub(crate) fn demo_refused(&mut self, cx: &mut Context<Self>) {
        let why = "createreply gave http 403: ErrorAccessDenied".to_owned();
        let account = self.active_id.clone();
        self.outbox.push(crate::outbox::Queued {
            account: account.clone(),
            kind: mail::ComposeKind::New,
            draft: mail::Draft {
                to: vec!["Ann <ann@example.com>".into()],
                subject: "Plan".into(),
                body: "Hi Ann".into(),
                ..mail::Draft::default()
            },
            dref: None,
            row: None,
            tries: 0,
            check: false,
            refused: Some(why.clone()),
        });
        self.toast(
            crate::bell::BellItem {
                when: chrono::Utc::now().timestamp(),
                title: crate::outbox::refused_title(&why),
                text: crate::outbox::refused_text(&self.notice_address(&account), &why),
                target: crate::bell::BellTarget::Outbox(account),
                mention: false,
                from_address: None,
            },
            None,
            None,
            cx,
        );
        cx.notify();
    }

    /// --demo-open=outbox-drawing: a refused mail with a drawing in its text (an
    /// inline picture by cid), to see that Open again shows the picture.
    pub(crate) fn demo_outbox_drawing(&mut self, cx: &mut Context<Self>) {
        let cid = "drawing1.demo@kopermail".to_owned();
        self.demo_refused(cx);
        if let Some(q) = self.outbox.last_mut() {
            q.draft.html = true;
            q.draft.subject = "Stand sketch".into();
            q.draft.body = format!(
                "<div>Hi Ann, the sketch of the stand:</div><div><img src=\"cid:{cid}\"></div><div>Pat</div>"
            );
            q.draft.attachments = vec![mail::Attachment {
                name: "drawing1.png".into(),
                content_type: "image/png".into(),
                bytes: demo_drawing_png(),
                inline_id: Some(cid),
            }];
        }
    }

    /// Open again and Retry under the card of a refused mail.
    pub(crate) fn outbox_actions(
        &self,
        toast: u64,
        account: &str,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use gpui::{IntoElement as _, ParentElement as _, Styled as _};
        use gpui_kit::assets::IconName;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::{Sizable as _, h_flex};
        let (open_acct, retry_acct) = (account.to_owned(), account.to_owned());
        let open = Button::new(("toast-outbox-open", toast as usize))
            .icon(IconName::SquarePen)
            .label("Open again")
            .small()
            .outline()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.bell.toasts.retain(|(t, _, _)| *t != toast);
                this.open_refused_for(&open_acct, cx);
                cx.notify();
            }));
        let retry = Button::new(("toast-outbox-retry", toast as usize))
            .icon(IconName::RefreshCw)
            .label("Retry")
            .small()
            .primary()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.bell.toasts.retain(|(t, _, _)| *t != toast);
                this.retry_refused(&retry_acct, cx);
            }));
        h_flex()
            .gap_2()
            .pt_2()
            .items_center()
            .child(open)
            .child(retry)
            .into_any_element()
    }
}

/// A made up drawing: two strokes on white, as the Draw tab would give.
fn demo_drawing_png() -> Vec<u8> {
    let mut img = image::RgbaImage::from_pixel(320, 140, image::Rgba([255, 255, 255, 255]));
    for x in 20..300u32 {
        let y = 70. + 40. * ((x as f32) / 30.).sin();
        for d in 0..4u32 {
            img.put_pixel(x, (y as u32 + d).min(139), image::Rgba([210, 30, 30, 255]));
        }
        img.put_pixel(x, 120, image::Rgba([20, 20, 20, 255]));
        img.put_pixel(x, 121, image::Rgba([20, 20, 20, 255]));
    }
    let mut out = Vec::new();
    let _ = img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_demo_drawing_is_a_png() {
        assert!(super::demo_drawing_png().starts_with(b"\x89PNG"));
    }
}
