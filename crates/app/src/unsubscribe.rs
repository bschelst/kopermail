// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Unsubscribe link next to the sender of a newsletter, and what a click does:
//! the one click POST of RFC 8058, a mail to the list, or the page in the browser.

use lang::tr;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div,
};
use mail::unsubscribe::{Action, Unsubscribe};

use crate::state::Shell;
use crate::theme::Palette;

/// the list server gets this long to answer
const POST_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

impl Shell {
    /// What the open mail offers to leave its list. Nothing for Junk or a faked
    /// sender: there a click tells the spammer the address is read.
    pub(crate) fn unsubscribe_of(&self, mail: &str) -> Option<&Unsubscribe> {
        let x = self.invites.get(mail)?;
        let flagged = matches!(x.sender, mail::extras::SenderCheck::Failed { .. });
        if flagged || self.in_junk(mail) {
            return None;
        }
        x.unsubscribe.as_ref()
    }

    /// The small link by the sender, None when the mail is from no list.
    pub(crate) fn unsubscribe_link(
        &self,
        mail: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let u = self.unsubscribe_of(mail)?;
        let tip = match u.action()? {
            Action::Post(_) => tr!("Leave this mailing list"),
            Action::Mail(_) => tr!("Leave this mailing list, a mail is sent for it"),
            Action::Browser(_) => tr!("Opens the page of the list in your browser"),
        };
        let id = mail.to_owned();
        let hover = p.accent;
        Some(
            div()
                .id("unsubscribe")
                .flex_none()
                .text_xs()
                .text_color(p.accent)
                .cursor_pointer()
                .hover(move |s| s.underline().text_color(hover))
                .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx))
                .child(tr!("Unsubscribe"))
                .on_click(cx.listener(move |this, _, _, cx| this.ask_unsubscribe(&id, cx))),
        )
    }

    pub(crate) fn ask_unsubscribe(&mut self, mail: &str, cx: &mut Context<Self>) {
        let Some(u) = self.unsubscribe_of(mail) else {
            return;
        };
        let (Some(action), target) = (u.action(), u.target()) else {
            return;
        };
        let from = self
            .selected()
            .map(|m| m.from_address.clone())
            .unwrap_or_default();
        let me = self.identity_of(&self.account_of_mail(mail)).1;
        let text = question_text(&action, &target, &from, &me);
        // the title names where it really goes, not who the mail says it is from
        let host = match &action {
            Action::Mail(m) => m.domain(),
            _ => target.clone(),
        };
        let yes = if matches!(action, Action::Browser(_)) {
            tr!("Open page")
        } else {
            tr!("Unsubscribe")
        };
        let id = mail.to_owned();
        self.ask(
            tr!("Unsubscribe via {host}?", host = host),
            text,
            yes,
            false,
            move |s, cx| s.run_unsubscribe(&id, action, cx),
            cx,
        );
    }

    fn run_unsubscribe(&mut self, mail: &str, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Browser(url) => match mail::format::safe_link(&url) {
                Some(u) => {
                    cx.open_url(&u);
                    self.notice = Some(tr!("Unsubscribe page opened in your browser").into());
                }
                None => self.notice = Some(tr!("Unsubscribe failed: the link was blocked").into()),
            },
            Action::Post(_) | Action::Mail(_) if self.demo => {
                self.unsubscribed(mail);
                self.notice = Some(tr!("Unsubscribed (demo, nothing was sent)").into());
            }
            Action::Post(url) => {
                self.notice = Some(tr!("Unsubscribing...").into());
                let job = self.rt.spawn(one_click(url));
                self.after_unsubscribe(mail, job, cx);
            }
            Action::Mail(m) => {
                // from the account that got the newsletter, also in All inboxes
                let owner = self.account_of_mail(mail);
                let Some(h) = self.handle_for(&owner) else {
                    self.notice = Some(tr!("Unsubscribe failed: sign in first").into());
                    return;
                };
                let (name, addr) = self.identity_of(&owner);
                self.notice = Some(tr!("Unsubscribing...").into());
                let job = self.rt.spawn(async move {
                    let mime = mail::unsubscribe::mailto_mime(&name, &addr, &m)?;
                    mail::send_mime(&h, &mime).await
                });
                self.after_unsubscribe(mail, job, cx);
            }
        }
        cx.notify();
    }

    /// done: the link goes, a second click would only send it again
    fn unsubscribed(&mut self, mail: &str) {
        if let Some(x) = self.invites.get_mut(mail) {
            x.unsubscribe = None;
        }
    }

    fn after_unsubscribe(
        &mut self,
        mail: &str,
        job: tokio::task::JoinHandle<anyhow::Result<()>>,
        cx: &mut Context<Self>,
    ) {
        let mail = mail.to_owned();
        cx.spawn(async move |this, cx| {
            let (ok, text) = match job.await {
                Ok(Ok(())) => (
                    true,
                    tr!("Unsubscribed, the list should stop sending mail").to_owned(),
                ),
                Ok(Err(e)) => (false, tr!("Unsubscribe failed: {e}", e = format!("{:#}", e))),
                Err(_) => (false, tr!("Unsubscribe failed").to_owned()),
            };
            let _ = this.update(cx, |s, cx| {
                if ok {
                    s.unsubscribed(&mail);
                }
                s.notice = Some(text);
                cx.notify();
            });
        })
        .detach();
    }
}

/// the text of the mail shown in the question at most this long
const SHOWN_BODY: usize = mail::unsubscribe::MAX_BODY;

/// The question before an unsubscribe: what happens, and for a mail what goes out
/// and to whom, with a plain word when that is not the domain of the sender.
fn question_text(action: &Action, target: &str, from: &str, me: &str) -> String {
    let of = if from.is_empty() {
        String::new()
    } else {
        tr!(" from {from}", from = from)
    };
    match action {
        Action::Post(_) => tr!(
            "{target} is told to stop sending you mail{of}. This happens at once, there is no undo.", target = target, of = of),
        Action::Browser(_) => {
            tr!("The page of {target} opens in your browser, finish it there.", target = target)
        }
        Action::Mail(m) => {
            let account = if me.is_empty() {
                tr!("your account").to_owned()
            } else {
                me.to_owned()
            };
            let body = m.body_text();
            let mut shown: String = body.chars().take(SHOWN_BODY).collect();
            if shown.len() < body.len() {
                shown.push_str("...");
            }
            let mut text = tr!(
                "A mail is sent from {account} to {to} to stop the mail{of}.\n\nSubject: {subject}\nText: {shown}", account = account, to = m.to, of = of, subject = m.subject_text(), shown = shown.trim());
            let sender_domain = from.rsplit_once('@').map_or("", |(_, d)| d);
            if !mail::unsubscribe::same_owner(&m.domain(), sender_domain) {
                text.push_str(&tr!(
                    "\n\nCareful: {domain} is not the domain of the sender{sender}. Only go on when you trust it.",
                    domain = m.domain(),
                    sender = if sender_domain.is_empty() {
                        String::new()
                    } else {
                        format!(" ({sender_domain})")
                    }
                ));
            }
            text
        }
    }
}

/// RFC 8058: POST `List-Unsubscribe=One-Click` to the https link. No cookies, only
/// public addresses (the picture way out), https all the way, a short wait.
async fn one_click(url: String) -> anyhow::Result<()> {
    use anyhow::Context as _;
    if !url
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        anyhow::bail!("only a https link is used");
    }
    let proxy = crate::mail_view::public_proxy().await?;
    let only_https = reqwest::redirect::Policy::custom(|a| {
        if a.previous().len() >= 3 || a.url().scheme() != "https" {
            a.stop()
        } else {
            a.follow()
        }
    });
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(proxy.url())?)
        .timeout(POST_WAIT)
        .redirect(only_https)
        .build()?;
    let answer = client
        .post(&url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body("List-Unsubscribe=One-Click")
        .send()
        .await
        .context("the list server did not answer")?;
    let status = answer.status();
    // a redirect to http stops here, that is no success
    if !status.is_success() {
        anyhow::bail!("the list server said {status}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail::unsubscribe::Mailto;

    fn mailto(to: &str) -> Action {
        Action::Mail(Mailto {
            to: to.into(),
            subject: Some("leave".into()),
            body: Some("x".repeat(400)),
        })
    }

    #[test]
    fn the_question_shows_what_goes_out() {
        let t = question_text(
            &mailto("leave@lists.shop.example"),
            "leave@lists.shop.example",
            "news@shop.example",
            "me@home.example",
        );
        assert!(t.contains("from me@home.example to leave@lists.shop.example"));
        assert!(t.contains("Subject: leave"));
        assert!(t.contains(&format!("Text: {}...", "x".repeat(SHOWN_BODY))));
        assert!(!t.contains("Careful"));
        // another owner than the sender: said plainly
        let t = question_text(
            &mailto("boss@victim.example"),
            "boss@victim.example",
            "news@shop.example",
            "",
        );
        assert!(t.contains("from your account"));
        assert!(t.contains("Careful: victim.example is not the domain of the sender (shop.example)"));
    }
}
