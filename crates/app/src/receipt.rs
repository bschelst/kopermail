// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail that asks a read receipt: the bar with Send receipt / Don't send, the
//! setting that answers by itself, and the receipt (RFC 8098) sent for every account.
//! What was answered is kept in the store, so a mail does not ask twice.

use gpui::{Context, Div, ParentElement as _, Styled as _, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::receipt::{Policy, ReceiptAsk, Situation, Step, decide};

use crate::state::Shell;
use crate::theme::Palette;

/// most answered mails kept in memory, the store has them all
const MAX_DONE: usize = 2000;

fn kv_key(mail: &str) -> String {
    format!("receipt-answered:{mail}")
}

fn policy(a: settings::ReceiptAnswer) -> Policy {
    match a {
        settings::ReceiptAnswer::Ask => Policy::Ask,
        settings::ReceiptAnswer::Never => Policy::Never,
        settings::ReceiptAnswer::Always => Policy::Always,
    }
}

impl Shell {
    /// The account a shown mail belongs to: All inboxes and a search mix them.
    pub(crate) fn account_of_mail(&self, mail: &str) -> String {
        self.mail_owner
            .get(mail)
            .cloned()
            .unwrap_or_else(|| self.active_id.clone())
    }

    /// (name, address) of an account, for a mail that goes out from it.
    pub(crate) fn identity_of(&self, account: &str) -> (String, String) {
        if account == self.active_id {
            return self.account.clone().unwrap_or_default();
        }
        self.others
            .iter()
            .find(|o| o.id == account)
            .map(|o| (o.name.clone(), o.address.clone()))
            .unwrap_or_default()
    }

    fn receipt_ask(&self, mail: &str) -> Option<&ReceiptAsk> {
        self.invites.get(mail)?.receipt.as_ref()
    }

    /// What to do with the receipt of the open mail now.
    fn receipt_step(&self, mail: &str) -> Step {
        let Some(ask) = self.receipt_ask(mail) else {
            return Step::Nothing;
        };
        let Some(m) = self.selected().filter(|m| m.id == mail) else {
            return Step::Nothing;
        };
        let me = self.own_addresses(&self.account_of_mail(mail));
        let check = self.invites.get(mail).map(|x| &x.sender);
        let from = m.from_address.trim().to_ascii_lowercase();
        let s = Situation {
            in_junk: self.in_junk(mail),
            sender_failed: matches!(check, Some(mail::extras::SenderCheck::Failed { .. })),
            sender_passed: matches!(check, Some(mail::extras::SenderCheck::Passed)),
            from_me: !from.is_empty() && me.contains(&from),
            answered: self.receipts_done.contains(mail),
        };
        decide(policy(self.settings.mail.send_receipts), ask, s)
    }

    /// The extras of a mail came in: was its receipt answered before, and does the
    /// setting send it by itself.
    pub(crate) fn receipt_arrived(&mut self, mail: &str, cx: &mut Context<Self>) {
        if self.receipt_ask(mail).is_none() {
            return;
        }
        let done = self
            .store_for(&self.account_of_mail(mail))
            .and_then(|st| {
                st.lock()
                    .ok()
                    .and_then(|s| s.get_kv(&kv_key(mail)).ok().flatten())
            })
            .is_some();
        if done {
            self.mark_receipt(mail, false);
            return;
        }
        if self.receipt_step(mail) == Step::Send {
            self.send_receipt(mail, true, cx);
        }
    }

    /// Remember the answer; in the store too when `keep`.
    fn mark_receipt(&mut self, mail: &str, keep: bool) {
        if self.receipts_done.len() > MAX_DONE {
            self.receipts_done.clear();
        }
        self.receipts_done.insert(mail.to_owned());
        if !keep {
            return;
        }
        // in the cache of the account the mail is in
        let Some(store) = self.store_for(&self.account_of_mail(mail)) else {
            return;
        };
        if let Ok(mut s) = store.lock()
            && let Err(e) = s.put_kv(&kv_key(mail), b"1", chrono::Utc::now().timestamp())
        {
            tracing::debug!("receipt answer not kept: {e}");
        }
    }

    fn skip_receipt(&mut self, mail: &str, cx: &mut Context<Self>) {
        self.mark_receipt(mail, true);
        self.notice = Some("No read receipt sent".into());
        cx.notify();
    }

    fn send_receipt(&mut self, mail: &str, automatic: bool, cx: &mut Context<Self>) {
        let (Some(ask), Some(m)) = (
            self.receipt_ask(mail).cloned(),
            self.selected().filter(|m| m.id == mail).cloned(),
        ) else {
            return;
        };
        // asked once, also when the send fails: no loop of receipts
        self.mark_receipt(mail, true);
        if self.demo {
            self.notice = Some(format!(
                "Read receipt sent to {} (demo, nothing was sent)",
                ask.to
            ));
            cx.notify();
            return;
        }
        // from the account that got the mail, also in All inboxes
        let owner = self.account_of_mail(mail);
        let Some(h) = self.handle_for(&owner) else {
            self.notice = Some("Read receipt not sent: sign in first".into());
            return;
        };
        let (name, addr) = self.identity_of(&owner);
        let original = self.invites.get(mail).and_then(|x| x.message_id.clone());
        let to = ask.to.clone();
        let job = self.rt.spawn(async move {
            let mdn = mail::receipt::build_mdn(&mail::receipt::Mdn {
                my_name: &name,
                my_address: &addr,
                to: &ask.to,
                subject: &m.subject,
                original_id: original.as_deref(),
                automatic,
                app: &format!("{}; {}", settings::APP_NAME, env!("CARGO_PKG_VERSION")),
            })?;
            mail::send_mime(&h, &mdn).await
        });
        cx.spawn(async move |this, cx| {
            let text = match job.await {
                Ok(Ok(())) => format!("Read receipt sent to {to}"),
                Ok(Err(e)) => format!("Read receipt not sent: {e:#}"),
                Err(_) => "Read receipt not sent".to_owned(),
            };
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(text);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The bar on a mail that asks a receipt and waits for the user.
    pub(crate) fn receipt_bar(
        &self,
        mail: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.receipt_step(mail) != Step::Ask {
            return None;
        }
        let ask = self.receipt_ask(mail)?;
        let who = self
            .selected()
            .map(|m| {
                if m.from.is_empty() {
                    m.from_address.clone()
                } else {
                    m.from.clone()
                }
            })
            .unwrap_or_default();
        let mut text = v_flex()
            .flex_1()
            .min_w(crate::theme::spx(200.))
            .child(format!("{who} asked for a read receipt"));
        if !ask.matches_sender {
            text = text.child(div().text_xs().text_color(p.muted).child(format!(
                "It would go to {}, not to the address the mail came from.",
                ask.to
            )));
        }
        let (a, b) = (mail.to_owned(), mail.to_owned());
        Some(
            h_flex()
                .gap_3()
                .items_center()
                .flex_wrap()
                .px_3()
                .py_2()
                .border_1()
                .border_color(p.border)
                .rounded_md()
                .text_sm()
                .child(div().text_color(p.muted).child(IconName::Info))
                .child(text)
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("receipt-send")
                                .outline()
                                .label("Send receipt")
                                .small()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.send_receipt(&a, false, cx)
                                })),
                        )
                        .child(
                            Button::new("receipt-skip")
                                .ghost()
                                .label("Don't send")
                                .small()
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.skip_receipt(&b, cx)),
                                ),
                        ),
                ),
        )
    }
}
