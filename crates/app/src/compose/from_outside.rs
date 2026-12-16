// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A new mail that starts with something in it: an email link of another program, or a
//! mail that goes along as a file (Forward as attachment).

use gpui::Context;
use mail::{Attachment, ComposeKind, Draft, MAX_TOTAL_ATTACHMENT_BYTES};

use crate::state::Shell;

const EML: &str = "message/rfc822";
/// letters of the subject in the file name
const MAX_NAME: usize = 80;

/// The subject as a file name that works everywhere.
pub(crate) fn eml_name(subject: &str) -> String {
    let name: String = subject
        .chars()
        .map(|c| if c.is_control() || crate::mail_ops::turns_text(c) || r#"/\:*?"<>|"#.contains(c) { ' ' } else { c })
        .take(MAX_NAME)
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(|c: char| c == '.' || c.is_whitespace());
    format!("{}.eml", if name.is_empty() { "mail" } else { name })
}

fn forward_subject(subject: &str) -> String {
    let low = subject.to_ascii_lowercase();
    if low.starts_with("fw:") || low.starts_with("fwd:") {
        subject.to_owned()
    } else {
        format!("FW: {subject}")
    }
}

impl Shell {
    /// A new mail from `account` with the fields of `draft`; its body is plain text, the
    /// signature comes under it.
    pub(crate) fn open_compose_signed(&mut self, account: String, draft: Draft, cx: &mut Context<Self>) {
        let mail = &self.settings.mail;
        let html = mail.compose_html;
        let body = if html {
            let sig = mail
                .default_signature(&account, false)
                .map(|s| super::snippet_html(&s.text));
            let text = (!draft.body.is_empty())
                .then(|| format!("<div>{}</div>", mail::format::text_to_html(&draft.body)));
            super::tpl_part::part_html(text.as_deref(), sig.as_deref())
        } else {
            match mail.default_signature(&account, false) {
                Some(s) => format!("{}\n\n{}", draft.body, s.text),
                None => draft.body.clone(),
            }
        };
        let read_receipt = mail.ask_read_receipt;
        let draft = Draft { body, html, read_receipt, ..draft };
        self.open_compose_with_account(account, draft, cx);
    }

    fn open_compose_with_account(&mut self, account: String, draft: Draft, cx: &mut Context<Self>) {
        // the open account says nothing: then its automatic Cc and Bcc come along
        let from = (account != self.active_id).then_some(account);
        match from {
            Some(a) => self.open_compose_from(a, ComposeKind::New, Some((draft, None)), cx),
            None => self.open_compose_with(ComposeKind::New, Some((draft, None)), cx),
        }
    }

    /// The whole mail as a .eml file in a new mail, as it came in.
    pub(crate) fn forward_as_attachment(&mut self, id: String, cx: &mut Context<Self>) {
        let account = self.account_of_mail(&id);
        let Some(m) = self
            .visible_messages()
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .or_else(|| self.selected().filter(|m| m.id == id).cloned())
            .or_else(|| {
                let st = self.store_for(&account)?;
                st.lock().ok()?.message(&id).ok().flatten()
            })
        else {
            return;
        };
        if self.demo {
            let text = crate::demo::body_for(&m).text;
            let raw = format!("From: {}\r\nSubject: {}\r\n\r\n{text}", m.from, m.subject);
            self.forward_file(account, &m.subject, raw.into_bytes(), cx);
            return;
        }
        let Some(h) = self.handle_for(&account) else {
            self.notice = Some("Forward as attachment: sign in first, the mail comes from the server".into());
            cx.notify();
            return;
        };
        let subject = m.subject;
        let id = crate::row_owner::real_id(&id).to_owned();
        self.notice = Some("Getting the mail to forward...".into());
        self.server_via(
            h,
            "Forward as attachment",
            move |h| async move { mail::folders::mime(&h, &id).await },
            move |shell, raw: String, cx| {
                shell.notice = None;
                shell.forward_file(account, &subject, raw.into_bytes(), cx);
            },
            cx,
        );
        cx.notify();
    }

    fn forward_file(&mut self, account: String, subject: &str, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.is_empty() || bytes.len() > MAX_TOTAL_ATTACHMENT_BYTES {
            self.notice = Some(if bytes.is_empty() {
                "Forward as attachment: the server gave an empty mail".into()
            } else {
                format!(
                    "That mail is {} MB, a mail can carry {} MB at most",
                    bytes.len().div_ceil(1024 * 1024),
                    MAX_TOTAL_ATTACHMENT_BYTES / (1024 * 1024)
                )
            });
            cx.notify();
            return;
        }
        let draft = Draft {
            subject: forward_subject(subject),
            attachments: vec![Attachment {
                name: eml_name(subject),
                content_type: EML.into(),
                bytes,
                inline_id: None,
            }],
            ..Draft::default()
        };
        self.open_compose_signed(account, draft, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_gets_a_safe_name() {
        assert_eq!(eml_name("RE: Budget 2026/27"), "RE Budget 2026 27.eml");
        assert_eq!(eml_name("../../etc/passwd"), "etc passwd.eml");
        assert_eq!(eml_name("  \n"), "mail.eml");
        assert_eq!(eml_name(&"é".repeat(300)).chars().count(), MAX_NAME + 4);
    }

    #[test]
    fn the_subject_gets_fw_once() {
        assert_eq!(forward_subject("Hi"), "FW: Hi");
        assert_eq!(forward_subject("Fwd: Hi"), "Fwd: Hi");
    }
}
