// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! S/MIME while writing: Sign and Encrypt in the Options tab, a lock per recipient
//! (can encrypt to them or not) and the question before an encrypted Send when
//! someone has no certificate.

use lang::{tr, trc};
use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::ComposeView;
use crate::ribbon;
use crate::smime_store::now_secs;
use crate::state::Shell;
use crate::theme::Palette;

/// What compose knows of S/MIME, a copy so drawing never reads the main window.
#[derive(Debug, Clone, Default)]
pub struct SmimeBook {
    /// the account it is written from has a certificate (or its owner)
    pub has_cert: bool,
    /// address -> end of validity of the cert we can encrypt to
    pub certs: HashMap<String, i64>,
}

impl SmimeBook {
    pub fn state(&self, address: &str, now: i64) -> smimemail::RecipientState {
        match self.certs.get(&address.trim().to_ascii_lowercase()) {
            None => smimemail::RecipientState::Missing,
            Some(end) if *end < now => smimemail::RecipientState::Expired,
            Some(_) => smimemail::RecipientState::Ready,
        }
    }
}

impl Shell {
    pub(crate) fn smime_book(&self, from: &str) -> SmimeBook {
        SmimeBook {
            has_cert: self.smime_key_account(from).is_some(),
            certs: self
                .settings
                .smime
                .contacts
                .iter()
                .map(|c| (c.address.clone(), c.not_after))
                .collect(),
        }
    }

    /// The S/MIME start of a new mail of `from`: on per the settings. Signing only with a
    /// cert, encrypt stays on without one: Send says then what is missing, else it went
    /// out readable without a word.
    pub(crate) fn smime_compose_init(&self, from: &str) -> (Option<mail::SmimeMode>, Arc<SmimeBook>) {
        let book = self.smime_book(from);
        let s = &self.settings.smime;
        let mode = mail::SmimeMode {
            sign: s.signs(from),
            encrypt: s.encrypts(from),
        };
        (start_mode(mode, book.has_cert), Arc::new(book))
    }
}

/// How a mail came in that only we could read. The answer goes out the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seal {
    Pgp,
    Smime,
}

/// The start of an answer to a mail that was encrypted: Encrypt is on, whatever the default
/// of the account is.
pub(super) fn sealed_start(
    seal: Option<Seal>,
    pgp: Option<mail::PgpMode>,
    smime: Option<mail::SmimeMode>,
) -> (Option<mail::PgpMode>, Option<mail::SmimeMode>) {
    match seal {
        None => (pgp, smime),
        Some(Seal::Pgp) => (Some(mail::PgpMode::Encrypt), None),
        Some(Seal::Smime) => (None, Some(mail::SmimeMode { encrypt: true, ..smime.unwrap_or_default() })),
    }
}

fn start_mode(want: mail::SmimeMode, has_cert: bool) -> Option<mail::SmimeMode> {
    want.some().filter(|m| has_cert || m.encrypt)
}

/// The bare addresses of an address line, lower case.
fn addresses(line: &str) -> Vec<String> {
    mail::split_addresses(line)
        .iter()
        .filter_map(|r| mail::bare_address(r).map(str::to_ascii_lowercase))
        .filter(|a| a.contains('@'))
        .collect()
}

/// Who of these can not get an encrypted mail.
pub(crate) fn unreachable(book: &SmimeBook, who: &[String], now: i64) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in who {
        if book.state(a, now) != smimemail::RecipientState::Ready && !out.contains(a) {
            out.push(a.clone());
        }
    }
    out
}

impl ComposeView {
    fn recipients(&self, cx: &Context<Self>) -> Vec<String> {
        [
            super::AddressField::To,
            super::AddressField::Cc,
            super::AddressField::Bcc,
        ]
        .iter()
        .flat_map(|f| addresses(&self.field_text(*f, cx)))
        .collect()
    }

    /// The certs may be new since the window opened (a signed mail came in): ask again.
    fn smime_refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.upgrade() {
            let book = shell.read(cx).smime_book(&self.account);
            self.smime_book = Arc::new(book);
        }
    }

    /// Sign and Encrypt with S/MIME, lit up when on. Turns PGP off.
    pub(super) fn smime_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mode = self.smime.unwrap_or_default();
        let no_cert = !self.smime_book.has_cert;
        let b = |id: &'static str, icon: IconName, label: &'static str, on: bool, tip: &'static str, encrypt: bool| {
            ribbon::sized(id, icon, label, true)
                .when(on, |b| b.primary())
                .tooltip(if no_cert {
                    tr!("Import your S/MIME certificate first (Settings > Encryption)")
                } else {
                    tip
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    let mut m = v.smime.unwrap_or_default();
                    if encrypt {
                        m.encrypt = !m.encrypt;
                    } else {
                        m.sign = !m.sign;
                    }
                    v.smime = m.some();
                    if v.smime.is_some() {
                        v.pgp = None;
                    }
                    v.smime_warn = None;
                    v.smime_refresh(cx);
                    v.encrypt_changed(cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        vec![
            b(
                "rb-smime-sign",
                IconName::BadgeCheck,
                tr!("Sign"),
                mode.sign,
                tr!("Sign with your S/MIME certificate, everyone can still read it"),
                false,
            ),
            b(
                "rb-smime-encrypt",
                IconName::Lock,
                tr!("Encrypt"),
                mode.encrypt,
                tr!("Encrypt with S/MIME: only recipients with a certificate can read it"),
                true,
            ),
        ]
    }

    /// Under the address lines when S/MIME is on: each recipient with a lock, green when
    /// we can encrypt to them.
    pub(super) fn smime_chips(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let mode = self.smime?;
        let who = self.recipients(cx);
        if who.is_empty() {
            return None;
        }
        let now = now_secs();
        let mut chips = div()
            .id("smime-chips")
            .flex()
            .flex_wrap()
            .gap_1()
            // a long list scrolls, the text stays in view
            .max_h(px(64.))
            .overflow_y_scroll();
        let mut seen: Vec<&String> = Vec::new();
        for (i, a) in who.iter().enumerate() {
            if seen.contains(&a) {
                continue;
            }
            seen.push(a);
            let (icon, color, tip) = match self.smime_book.state(a, now) {
                smimemail::RecipientState::Ready => (IconName::Lock, p.success, tr!("Can encrypt: a valid certificate is known")),
                smimemail::RecipientState::Expired => (IconName::LockOpen, p.warning, tr!("The certificate ran out: can not encrypt")),
                smimemail::RecipientState::Missing | smimemail::RecipientState::Unusable => {
                    (IconName::LockOpen, if mode.encrypt { p.danger } else { p.muted }, tr!("No certificate: can not encrypt to this person"))
                }
            };
            chips = chips.child(
                h_flex()
                    .id(("smime-chip", i))
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .text_xs()
                    .border_1()
                    .border_color(color)
                    .rounded_md()
                    .child(div().text_color(color).child(icon))
                    .child(a.clone())
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)),
            );
        }
        Some(
            h_flex()
                .gap_3()
                .py_1()
                .border_b_1()
                .border_color(p.border)
                .items_start()
                // the same column as To, Cc and Subject: label centered under the
                // buttons, chips where the names of the tokens start
                .child(
                    div()
                        .w(crate::theme::spx(80.))
                        .flex_none()
                        .pt(px(3.))
                        .text_sm()
                        .text_color(p.muted)
                        .text_center()
                        .child("S/MIME"),
                )
                .child(div().flex_1().min_w_0().pl(px(6.)).child(chips)),
        )
    }

    /// Encrypt is on and someone has no certificate: show who, do not send yet.
    pub(super) fn smime_missing_before_send(&mut self, draft: &mail::Draft, cx: &mut Context<Self>) -> bool {
        if !draft.smime.is_some_and(|m| m.encrypt) {
            return false;
        }
        self.smime_refresh(cx);
        let who: Vec<String> = draft
            .to
            .iter()
            .chain(&draft.cc)
            .chain(&draft.bcc)
            .filter_map(|r| mail::bare_address(r).map(str::to_ascii_lowercase))
            .collect();
        let missing = unreachable(&self.smime_book, &who, now_secs());
        if missing.is_empty() {
            return false;
        }
        self.smime_warn = Some(missing);
        cx.notify();
        true
    }

    fn send_signed_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.smime = self
            .smime
            .map(|m| mail::SmimeMode { encrypt: false, ..m })
            .and_then(|m| m.some());
        self.smime_warn = None;
        self.send_now(window, cx);
    }

    /// Who can not read the encrypted mail, with Send signed only and Cancel.
    pub(super) fn smime_warn_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let who = self.smime_warn.as_ref()?;
        let signs = self.smime.is_some_and(|m| m.sign);
        Some(
            h_flex()
                .mx_4()
                .mb_1()
                .px_3()
                .py_2()
                .gap_3()
                .items_center()
                .border_1()
                .border_color(p.danger)
                .rounded_md()
                .child(div().text_color(p.danger).child(IconName::LockOpen))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .child(tr!(
                            "No valid S/MIME certificate for {n} of the recipients, they can not read an encrypted mail:", n = who.len()))
                        .child(
                            div()
                                .id("smime-missing")
                                .max_h(px(72.))
                                .overflow_y_scroll()
                                .text_color(p.muted)
                                .child(who.join(", ")),
                        )
                        .when(self.sealed_quote, |d| d.child(lang::text(super::checks::QUOTE_READABLE)))
                        .child(div().text_xs().text_color(p.muted).child(
                            tr!("A signed mail from them brings their certificate. Or remove them, or send without encryption."),
                        )),
                )
                .child(
                    Button::new("smime-send-plain")
                        .label(if signs { tr!("Send signed only") } else { tr!("Send unencrypted") })
                        .small()
                        .danger().outline()
                        .on_click(cx.listener(|v, _, window, cx| v.send_signed_only(window, cx))),
                )
                .child(
                    Button::new("smime-send-cancel")
                        .label(trc!("send|Cancel"))
                        .small()
                        .outline()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.smime_warn = None;
                            cx.notify();
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smimemail::RecipientState as R;

    #[test]
    fn an_answer_to_an_encrypted_mail_is_encrypted() {
        let sign = Some(mail::SmimeMode { sign: true, encrypt: false });
        let both = Some(mail::SmimeMode { sign: true, encrypt: true });
        assert_eq!(sealed_start(None, None, sign), (None, sign));
        assert_eq!(sealed_start(Some(Seal::Smime), Some(mail::PgpMode::Sign), sign), (None, both));
        assert_eq!(sealed_start(Some(Seal::Pgp), None, both), (Some(mail::PgpMode::Encrypt), None));
    }

    #[test]
    fn encrypt_stays_on_without_a_certificate() {
        let m = |sign, encrypt| mail::SmimeMode { sign, encrypt };
        assert_eq!(start_mode(m(true, true), false), Some(m(true, true)));
        assert_eq!(start_mode(m(false, true), false), Some(m(false, true)));
        assert_eq!(start_mode(m(true, false), false), None);
        assert_eq!(start_mode(m(true, false), true), Some(m(true, false)));
        assert_eq!(start_mode(m(false, false), true), None);
    }

    fn book() -> SmimeBook {
        SmimeBook {
            has_cert: true,
            certs: [("ann@x.org".to_string(), 2_000), ("old@x.org".to_string(), 500)].into(),
        }
    }

    #[test]
    fn recipient_lock_states() {
        let b = book();
        assert_eq!(b.state("Ann@X.org", 1_000), R::Ready);
        assert_eq!(b.state("old@x.org", 1_000), R::Expired);
        assert_eq!(b.state("new@x.org", 1_000), R::Missing);
    }

    #[test]
    fn who_can_not_get_encrypted_mail() {
        let who = ["ann@x.org", "old@x.org", "new@x.org", "new@x.org"].map(String::from);
        assert_eq!(unreachable(&book(), &who, 1_000), vec!["old@x.org".to_string(), "new@x.org".to_string()]);
        assert!(unreachable(&book(), &["ann@x.org".to_string()], 1_000).is_empty());
    }

    #[test]
    fn address_lines_are_split() {
        assert_eq!(addresses("Ann <Ann@x.org>; bob@y.org, junk"), vec!["ann@x.org", "bob@y.org"]);
    }
}
