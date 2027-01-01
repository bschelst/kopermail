// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! S/MIME on screen: an opened signed or encrypted mail (with the bar on top), and the
//! Settings > Encryption (S/MIME) page.

use lang::tr;
use gpui::{Context, Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};

use crate::smime_store::now_secs;
use crate::state::Shell;
use crate::theme::Palette;

/// What was found on an opened S/MIME mail.
#[derive(Debug, Clone, Default)]
pub struct SmimeView {
    pub id: String,
    pub done: bool,
    pub encrypted: bool,
    pub signature: Option<smimemail::Signature>,
    /// the signer cert is made for the From address
    pub from_matches: bool,
    pub error: Option<String>,
}

pub(crate) fn day(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "?".into())
}

impl Shell {
    /// After a mail opened: an S/MIME mail (by its parts) is opened with my
    /// certificates, once per mail.
    pub(crate) fn smime_check(&mut self, id: &str, cx: &mut Context<Self>) {
        match &self.smime.view {
            Some(v) if v.id == id => return,
            Some(_) => self.smime.view = None,
            None => {}
        }
        let by_files = self.attachments.iter().any(|a| {
            let n = a.name.to_ascii_lowercase();
            let t = a.content_type.to_ascii_lowercase();
            n == "smime.p7m" || n == "smime.p7s" || t.contains("pkcs7")
        });
        if !by_files || self.handle.is_none() {
            return;
        }
        self.smime.view = Some(SmimeView { id: id.to_owned(), ..SmimeView::default() });
        let mid = id.to_owned();
        let id = id.to_owned();
        self.server(
            tr!("Opening the S/MIME mail"),
            move |h| async move { mail::folders::mime(&h, &mid).await },
            move |shell, raw: String, cx| {
                if shell.selected_message.as_deref() == Some(id.as_str()) {
                    shell.smime_show(&id, raw.as_bytes(), cx);
                }
            },
            cx,
        );
    }

    /// Open the raw mail and show what is inside. The plain text of an encrypted mail
    /// only lives in memory, never in the cache.
    pub(crate) fn smime_show(&mut self, id: &str, raw: &[u8], cx: &mut Context<Self>) {
        let now = now_secs();
        // the open account first, then my other ones (encrypted to an other address of mine)
        let mut order: Vec<String> = self.smime_key_account(&self.active_id).into_iter().collect();
        for a in self.settings.smime.keys.keys() {
            if !order.contains(a) {
                order.push(a.clone());
            }
        }
        let mut out = smimemail::open(raw, None, now);
        if out.is_err() {
            for a in &order {
                let Some(me) = self.smime_identity_own(a) else { continue };
                out = smimemail::open(raw, Some(&me), now);
                if out.is_ok() {
                    break;
                }
            }
        }
        let from = self
            .selected()
            .map(|m| m.from_address.to_ascii_lowercase())
            .unwrap_or_default();
        match out {
            Ok(Some(o)) => {
                let from_matches = o
                    .signature
                    .as_ref()
                    .and_then(|s| s.signer.as_ref())
                    .is_some_and(|c| !from.is_empty() && c.has_email(&from));
                // a good signature from the sender: their cert, to encrypt to them later. Only
                // with a trusted chain: a self signed cert with the address of a contact in it
                // would else take the place of the real one, and the next encrypted mail
                // goes to who made it
                if let Some(s) = &o.signature
                    && s.valid
                    && s.untrusted.is_none()
                    && from_matches
                    && let Some(der) = &s.signer_der
                    && let Ok(list) = self.smime_add_contact_cert(der, Some(&from), true, cx)
                    && !list.is_empty()
                {
                    tracing::info!("smime: kept a certificate from a signed mail");
                }
                self.smime.view = Some(SmimeView {
                    id: id.to_owned(),
                    done: true,
                    encrypted: o.encrypted,
                    signature: o.signature,
                    from_matches,
                    error: None,
                });
                if let Some(v) = imapmail::message_json(id, &o.mail) {
                    let body = mail::parse_body(&v, id);
                    let seal = o.encrypted.then_some(crate::compose::Seal::Smime);
                    self.show_opened(id, body, seal, cx);
                }
            }
            Ok(None) => self.smime.view = None,
            Err(e) => {
                self.smime.view = Some(SmimeView {
                    id: id.to_owned(),
                    done: true,
                    error: Some(format!("{e:#}")),
                    ..SmimeView::default()
                })
            }
        }
        cx.notify();
    }

    /// The bar on top of an S/MIME mail: encrypted, signed by whom, checked or not.
    pub(crate) fn smime_bar(&self, id: &str, p: &Palette) -> Option<Div> {
        let v = self.smime.view.as_ref().filter(|v| v.id == id)?;
        let (icon, color, text) = smime_bar_text(v, p);
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .border_1()
                .border_color(color)
                .rounded_md()
                .text_sm()
                .child(div().flex_none().text_color(color).child(icon))
                // a long signer name wraps, it does not run out of the bar
                .child(div().flex_1().min_w_0().child(text)),
        )
    }
}

fn smime_bar_text(v: &SmimeView, p: &Palette) -> (IconName, gpui::Hsla, String) {
    if let Some(e) = &v.error {
        return (IconName::TriangleAlert, p.danger, tr!("This S/MIME mail could not be opened: {e}", e = e));
    }
    if !v.done {
        return (IconName::Info, p.muted, tr!("Opening the S/MIME mail...").into());
    }
    let mut parts = Vec::new();
    if v.encrypted {
        parts.push(tr!("Encrypted (S/MIME)").to_owned());
    }
    let Some(s) = &v.signature else {
        // anyone can encrypt to your certificate: the lock says nobody read it on the way,
        // not who sent it. So no "trusted" accent colour, that is for a checked signer
        parts.push(tr!("not signed, the sender is not proven").into());
        let c = if v.encrypted { p.muted } else { p.warning };
        return (IconName::Lock, c, parts.join(", "));
    };
    let who = s
        .signer
        .as_ref()
        .map(|c| match c.emails.first() {
            Some(e) => format!("{} <{e}>", c.subject),
            None => c.subject.clone(),
        })
        .unwrap_or_else(|| tr!("an unknown signer").into());
    if !s.valid {
        let why = s.problem.clone().unwrap_or_default();
        parts.push(tr!("signed by {who}, but the signature does not fit: {why}", who = who, why = shown_reason(&why)));
        return (IconName::TriangleAlert, p.danger, parts.join(", "));
    }
    let mut color = p.success;
    let mut icon = IconName::ShieldCheck;
    match &s.untrusted {
        None => parts.push(tr!("signed by {who} (checked, but not if the certificate was revoked)", who = who)),
        Some(why) => {
            parts.push(tr!("signed by {who}, certificate not verified against a trusted root ({why})", who = who, why = shown_reason(why)));
            color = p.warning;
            icon = IconName::ShieldAlert;
        }
    }
    if !v.from_matches {
        parts.push(tr!("the certificate is not for the sender address").into());
        color = p.warning;
        icon = IconName::ShieldAlert;
    }
    (icon, color, parts.join(", "))
}

/// Why a certificate is not trusted, in the language of the app. The texts come from the
/// smimemail crate, one that is not in here is shown like it is.
fn shown_reason(why: &str) -> &str {
    match why {
        "not from a trusted authority" => tr!("not from a trusted authority"),
        "the certificate is expired" => tr!("the certificate is expired"),
        "the certificate is not valid yet" => tr!("the certificate is not valid yet"),
        "signed with SHA-1, an old hash that can be forged" => tr!("signed with SHA-1, an old hash that can be forged"),
        "not checked" => tr!("not checked"),
        "the mail was changed after it was signed" => tr!("the mail was changed after it was signed"),
        "the mail was changed after it was signed (or a wrong certificate)" => {
            tr!("the mail was changed after it was signed (or a wrong certificate)")
        }
        "the certificate of the signer is not in the mail" => tr!("the certificate of the signer is not in the mail"),
        "no signer in the signature" => tr!("no signer in the signature"),
        other => other,
    }
}

impl Shell {
    /// The account the S/MIME page shows: the picked one while it exists, else the open one.
    fn smime_page_account(&self) -> String {
        let all = self.ordered_accounts();
        self.smime
            .account
            .clone()
            .filter(|a| all.contains(a))
            .unwrap_or_else(|| self.active_id.clone())
    }

    pub(crate) fn page_smime(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(crate::ui::section_title("S/MIME", p).pt_2())
            .child(div().text_sm().text_color(p.muted).child(
                tr!("Sign and encrypt mail with an S/MIME certificate, the way Outlook, Apple Mail and \
                 Thunderbird do it. Your certificate comes as a .p12 or .pfx file from your company \
                 or a certificate authority. Certificates of others are kept from their signed mail."),
            ))
            .child(self.smime_own_section(p, cx))
            .child(self.smime_others_section(p, cx))
    }

    fn smime_own_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let id = self.smime_page_account();
        let ids = self.ordered_accounts();
        // the account on its own line at the left, one button with a list
        let pick: crate::account_menu::OnPick = std::rc::Rc::new(|this, id, cx| {
            this.smime.account = Some(id);
            cx.notify();
        });
        let out = div()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.account_menu("smime-account", &ids, &id, pick, p, cx).map(|b| div().flex().child(b)));
        if self.no_account() {
            return out.child(crate::ui::caption(tr!("Add an account first, a certificate belongs to an account."), p));
        }
        let mine = div().flex().flex_col().gap_1().pb_2().border_b_1().border_color(p.border);
        let now = now_secs();
        let mine = match self.smime_own_info(&id) {
            Some(c) => {
                let (r, a) = (id.clone(), id.clone());
                let status = if c.valid_at(now) {
                    tr!("valid until {date}", date = day(c.not_after))
                } else {
                    tr!("not valid now ({from} to {until})", from = day(c.not_before), until = day(c.not_after))
                };
                let buttons = div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("smime-replace")
                            .icon(IconName::Upload)
                            .label(tr!("Replace..."))
                            .small()
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| this.smime_pick_p12(a.clone(), cx))),
                    )
                    .child(
                        Button::new("smime-remove")
                            .icon(IconName::Trash)
                            .label(tr!("Remove"))
                            .small()
                            .danger().outline()
                            .on_click(cx.listener(move |this, _, _, cx| this.smime_remove_mine(r.clone(), cx))),
                    );
                mine.child(crate::ui::title_row(tr!("Your certificate"), buttons))
                    .child(info_line(tr!("Name"), &c.subject, p))
                    .child(info_line(tr!("Mail"), &c.emails.join(", "), p))
                    .child(info_line(tr!("Issued by"), &c.issuer, p))
                    .child(info_line(tr!("Validity"), &status, p))
                    .child(info_line(tr!("Fingerprint"), &crate::pgp_mine::short_fp(&c.fingerprint), p))
            }
            None => {
                let a = id.clone();
                let title = match self.smime_key_account(&id).filter(|o| *o != id) {
                    Some(o) => tr!("This shared mailbox uses the certificate of {account}", account = self.account_name(&o)),
                    None => tr!("This account has no S/MIME certificate yet").to_owned(),
                };
                // the same button as "Import certificate" below: outline and small
                mine.child(crate::ui::title_row(
                    title,
                    Button::new("smime-import-mine")
                        .icon(IconName::Upload)
                        .label(tr!("Import my certificate (.p12, .pfx)..."))
                        .small()
                        .outline()
                        .tooltip(tr!("The file with your key and certificate, it asks its password"))
                        .on_click(cx.listener(move |this, _, _, cx| this.smime_pick_p12(a.clone(), cx))),
                ))
            }
        };
        let (signs, encrypts) = (self.settings.smime.signs(&id), self.settings.smime.encrypts(&id));
        let (f1, f2) = (id.clone(), id.clone());
        out.child(mine)
            .child(
                crate::ui::toggle_row(
                    "smime-sign-default",
                    tr!("Sign new mail"),
                    Some(tr!("Every new mail of this account is signed with S/MIME, turn it off per mail under Options")),
                    signs,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let a = f1.clone();
                    this.update_settings(move |s| s.smime.set_signs(&a, !signs), cx);
                })),
            )
            .child(
                crate::ui::toggle_row(
                    "smime-encrypt-default",
                    tr!("Encrypt new mail"),
                    Some(tr!("New mail starts encrypted. Before sending you are told who has no certificate")),
                    encrypts,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let a = f2.clone();
                    this.update_settings(move |s| s.smime.set_encrypts(&a, !encrypts), cx);
                })),
            )
    }

    fn smime_others_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let list = &self.settings.smime.contacts;
        let now = now_secs();
        let head = crate::ui::title_row(
            tr!("Certificates of others ({n})", n = list.len()),
            Button::new("smime-import-other")
                .icon(IconName::Upload)
                .label(tr!("Import certificate (.cer, .pem)..."))
                .small()
                .outline()
                .on_click(cx.listener(|this, _, _, cx| this.smime_pick_cert_file(cx))),
        );
        let mut rows = div()
            .id("smime-contacts")
            .flex()
            .flex_col()
            // can get long: a few thousand learned ones, it scrolls
            .max_h(px(360.))
            .overflow_y_scroll();
        if list.is_empty() {
            rows = rows.child(div().text_sm().text_color(p.muted).py_2().child(
                tr!("None yet. A signed mail from someone keeps their certificate here, then you can send them encrypted mail."),
            ));
        }
        for (i, c) in list.iter().enumerate() {
            let addr = c.address.clone();
            let (state, color) = if c.not_after < now {
                (tr!("expired {date}", date = day(c.not_after)), p.danger)
            } else {
                (tr!("until {date}", date = day(c.not_after)), p.muted)
            };
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().flex_1().min_w_0().truncate().child(c.address.clone()))
                    .child(div().text_xs().text_color(p.muted).child(if c.learned { tr!("from a signed mail") } else { tr!("imported") }))
                    .child(div().text_xs().text_color(color).child(state))
                    .child(
                        // a row in a list: a quiet bin like the colour rules, not a red button per row
                        Button::new(("smime-contact-remove", i))
                            .icon(IconName::Trash)
                            .ghost()
                            .xsmall()
                            .tooltip(tr!("Remove"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let a = addr.clone();
                                this.update_settings(move |s| s.smime.forget(&a), cx);
                            })),
                    ),
            );
        }
        div().flex().flex_col().gap_2().child(head).child(rows)
    }
}

fn info_line(label: &str, value: &str, p: &Palette) -> Div {
    div()
        .flex()
        .gap_3()
        .text_sm()
        .child(div().w(crate::theme::spx(90.)).flex_none().text_color(p.muted).child(label.to_owned()))
        .child(div().flex_1().min_w_0().truncate().child(value.to_owned()))
}
