// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The card of a mail the server refused: it waits in the Local outbox, the card has
//! Open again (back in a compose) and Retry (send it once more as it is).

use lang::{tr, trn};
use gpui::Context;

use crate::state::Shell;

/// Can Retry on a card send this refused mail again?
pub(crate) fn retry_goes(q: &crate::outbox::Queued) -> bool {
    !(q.merge && (q.draft.maybe_sent.is_some() || q.refused.as_deref().is_some_and(crate::outbox::maybe_out)))
}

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
                tr!("this account").into()
            } else {
                tr!("an other account").into()
            }
        })
    }

    /// The refused mails of `account` wait for the server again, from try 0. Not those of a mail
    /// merge that may have gone out: the card is about an other mail then, so it is not a yes.
    pub(crate) fn retry_refused(&mut self, account: &str, cx: &mut Context<Self>) {
        let mut list = std::mem::take(&mut self.outbox);
        let mut n = 0;
        let mut merge = false;
        let mut left = 0;
        for q in list.iter_mut().filter(|q| q.account == account && q.refused.is_some()) {
            if !retry_goes(q) {
                left += 1;
                continue;
            }
            q.refused = None;
            // the user saw that it may have gone out and wants it sent
            q.draft.maybe_sent = None;
            q.tries = 0;
            merge |= q.merge;
            n += 1;
        }
        self.outbox = list;
        if left > 0 {
            self.outbox_panel = true;
            self.local.panel = false;
        }
        if n == 0 {
            if left > 0 {
                self.notice = Some(trn!(left,
                    "{n} mail of the mail merge may have gone out: open it in the Local outbox",
                    "{n} mails of the mail merge may have gone out: open them one by one in the Local outbox"));
                cx.notify();
            }
            return;
        }
        tracing::info!("outbox: {n} refused mail(s) of {account} are tried again");
        // the rows get the cleared mark too, so a restart does not bring the refusal back
        self.save_rows_of(account);
        if self.ready_handle(account).is_none() {
            self.notice = Some(tr!("Not signed in, the mail waits in the Local outbox for the connection").into());
        } else {
            self.notice = Some(tr!("Sending again...").into());
        }
        self.flush_outbox_for(account, cx);
        if merge {
            self.merge_again(cx);
        }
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
            merge: false,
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
            .label(tr!("Open again"))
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
            .label(tr!("Retry"))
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

    #[test]
    fn retry_leaves_a_merge_mail_that_may_be_out() {
        let q = |merge: bool, why: &str| crate::outbox::Queued {
            account: "a".into(),
            kind: mail::ComposeKind::New,
            draft: mail::Draft::default(),
            dref: None,
            row: None,
            tries: 0,
            check: false,
            refused: Some(why.into()),
            merge,
        };
        assert!(super::retry_goes(&q(true, "550 no such user")));
        assert!(!super::retry_goes(&q(true, imapmail::MAYBE_SENT)));
        assert!(!super::retry_goes(&q(true, crate::outbox::merge::STOPPED)));
        // refused in the end, but a try before that one broke halfway
        let mut broke = q(true, "550 no such user");
        broke.draft.maybe_sent = Some("mark".into());
        assert!(!super::retry_goes(&broke));
        // the card of a normal mail says it is that mail
        assert!(super::retry_goes(&q(false, imapmail::MAYBE_SENT)));
    }
}
