// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Sign in with Google" for gmail. The user brings an own Google Cloud OAuth client
//! (type Desktop app): its id is in the settings, its secret in the keyring, or both
//! come from KOPERMAIL_GOOGLE_CLIENT_ID / KOPERMAIL_GOOGLE_CLIENT_SECRET. The sign-in
//! runs in the system browser, only the refresh token is kept (keyring).

use lang::{tk, tr};
use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _,
};
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use settings::{AccountKind, MailAuth};

use crate::server_session::{GOOGLE_CLIENT_SECRET, google_secret_name};
use crate::state::Shell;
use crate::theme::Palette;

const HELP: &str = tk!("Sign in with Google uses an OAuth client of your own. In the Google Cloud console: make a project, enable the Gmail API, fill in the OAuth consent screen (add yourself as test user), then Credentials > Create credentials > OAuth client ID > Desktop app. Paste its client id and secret here. The scope asked is https://mail.google.com/ (IMAP and SMTP).");

pub struct GoogleForm {
    id: Entity<InputState>,
    /// empty keeps the saved secret
    secret: Entity<InputState>,
    error: Option<String>,
}

/// Who gets the token of a sign-in.
#[derive(Debug, Clone)]
pub(crate) enum GoogleTarget {
    /// a new gmail account
    New { address: String, name: String },
    /// an imap account that signs in again or switches from a password
    Existing(String),
}

pub(crate) fn is_gmail_host(h: &str) -> bool {
    let h = h.to_ascii_lowercase();
    h == "imap.gmail.com" || h == "imap.googlemail.com"
}

pub(crate) fn is_gmail_address(a: &str) -> bool {
    a.trim()
        .rsplit_once('@')
        .is_some_and(|(_, d)| matches!(d.to_ascii_lowercase().as_str(), "gmail.com" | "googlemail.com"))
}

impl Shell {
    pub(crate) fn open_google_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.settings.google.client_id.clone();
        let id = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("123456789-abc.apps.googleusercontent.com")
                .default_value(now)
        });
        id.update(cx, |s, cx| s.focus(window, cx));
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Empty: keep the saved secret (it is optional)"))
                .masked(true)
        });
        self.google_form = Some(GoogleForm {
            id,
            secret,
            error: None,
        });
        cx.notify();
    }

    fn google_form_save(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.google_form else {
            return;
        };
        let id = f.id.read(cx).value().trim().to_owned();
        let secret = f.secret.read(cx).value().trim().to_owned();
        let problem = if !id.is_empty() && !imapmail::oauth::valid_client_id(&id) {
            Some(tr!("That is no Google client id (it ends in .apps.googleusercontent.com)").to_owned())
        } else if !secret.is_empty() && !imapmail::oauth::valid_secret(&secret) {
            Some(tr!("The client secret has characters that can not be in one").to_owned())
        } else if !secret.is_empty()
            && let Err(e) = vault::secret_set(GOOGLE_CLIENT_SECRET, &secret)
        {
            Some(tr!("The secret could not go into the keyring: {e}", e = e))
        } else {
            None
        };
        if let Some(p) = problem {
            if let Some(f) = self.google_form.as_mut() {
                f.error = Some(p);
            }
            cx.notify();
            return;
        }
        if id.is_empty() {
            // no client: no secret either
            vault::secret_delete(GOOGLE_CLIENT_SECRET);
        }
        self.update_settings(move |s| s.google.client_id = id, cx);
        self.google_form = None;
        self.notice = Some(tr!("Google sign-in saved").into());
        cx.notify();
    }

    /// Start a sign-in in the browser. The result comes back in `google_done`.
    pub(crate) fn start_google_sign_in(&mut self, target: GoogleTarget, cx: &mut Context<Self>) {
        let Some(client) = self.google_client() else {
            self.notice = Some(tr!("Set a Google client id first (Settings > Accounts)").into());
            cx.notify();
            return;
        };
        if self.google_wait.is_some() {
            return;
        }
        let hint = match &target {
            GoogleTarget::New { address, .. } => Some(address.clone()),
            GoogleTarget::Existing(id) => self.extra_entry(id).map(|e| e.address),
        };
        self.google_wait = Some(tr!("Sign in in the browser window that opened...").into());
        tracing::info!("google sign-in started");
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let started = rt
                .spawn(async move { imapmail::oauth::SignIn::start(client, hint.as_deref()).await })
                .await;
            let sign_in = match started {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => return finish(&this, cx, target, Err(format!("{e:#}"))),
                Err(e) => return finish(&this, cx, target, Err(e.to_string())),
            };
            let url = sign_in.url.clone();
            let _ = this.update(cx, |_, cx| cx.open_url(&url));
            let done = rt
                .spawn(async move { sign_in.finish(&netproxy::client().unwrap_or_else(|_| reqwest::Client::new())).await })
                .await;
            let res = match done {
                Ok(Ok(t)) => t.refresh.ok_or_else(|| tr!("google gave no refresh token").to_owned()),
                Ok(Err(e)) => Err(format!("{e:#}")),
                Err(e) => Err(e.to_string()),
            };
            finish(&this, cx, target, res);
        })
        .detach();
        cx.notify();
    }

    fn google_done(&mut self, target: GoogleTarget, res: Result<String, String>, cx: &mut Context<Self>) {
        self.google_wait = None;
        let refresh = match res {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("google sign-in failed: {e}");
                self.notice = Some(tr!("Google sign-in did not work: {e}", e = e));
                cx.notify();
                return;
            }
        };
        match target {
            GoogleTarget::New { address, name } => {
                let id = format!("a{}", chrono::Utc::now().timestamp_millis());
                if let Err(e) = vault::secret_set(&google_secret_name(&id), &refresh) {
                    self.notice = Some(tr!("The sign-in could not go into the keyring: {e}", e = e));
                    cx.notify();
                    return;
                }
                let kind = AccountKind::Imap {
                    imap_host: "imap.gmail.com".into(),
                    imap_port: 993,
                    smtp_host: "smtp.gmail.com".into(),
                    smtp_port: 465,
                    username: address.clone(),
                    auth: MailAuth::Google,
                };
                match self.new_imap_account(id.clone(), address, name, kind, cx) {
                    Ok(()) => self.imap_form = None,
                    Err(e) => {
                        vault::secret_delete(&google_secret_name(&id));
                        self.notice = Some(e);
                    }
                }
            }
            GoogleTarget::Existing(id) => {
                if let Err(e) = vault::secret_set(&google_secret_name(&id), &refresh) {
                    self.notice = Some(tr!("The sign-in could not go into the keyring: {e}", e = e));
                    cx.notify();
                    return;
                }
                let id2 = id.clone();
                self.update_settings(
                    move |s| {
                        if let Some(AccountKind::Imap { auth, .. }) =
                            s.accounts.iter_mut().find(|a| a.id == id2).map(|a| &mut a.kind)
                        {
                            *auth = MailAuth::Google;
                        }
                    },
                    cx,
                );
                if let Some(s) = self.account_edit.as_mut().and_then(|f| f.server.as_mut()) {
                    s.auth = MailAuth::Google;
                }
                // the password is not used anymore
                vault::secret_delete(&crate::accounts::imap_secret_name(&id));
                self.reconnect_account(&id, None, cx);
                self.notice = Some(tr!("Signed in with Google, the account connects again").into());
            }
        }
        cx.notify();
    }

    /// The "Google sign-in" part of the Account page.
    pub(crate) fn google_section_view(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let from_env = self.settings.google.client_id.is_empty() && self.google_ready();
        let state = if from_env {
            tr!("Client id from {place}", place = imapmail::oauth::ENV_CLIENT_ID)
        } else if self.settings.google.client_id.is_empty() {
            tr!("Not set: Gmail works with an app password only").to_owned()
        } else {
            tr!("Client id {id}", id = self.settings.google.client_id)
        };
        // one short line in the row, the 4 lines of steps only show once the form is
        // open, there they are needed
        let desc = tr!("{state}. Needs an OAuth client of your own", state = state);
        let control = div().when(self.google_form.is_none(), |d| {
            d.child(
                Button::new("google-setup")
                    .label(tr!("Set client id"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.open_google_form(window, cx))),
            )
        });
        let mut col = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(crate::ui::row(tr!("Google sign-in (Gmail)"), Some(&desc), control, p));
        if let Some(f) = &self.google_form {
            col = col
                .child(crate::ui::caption(lang::text(HELP), p))
                .child(self.google_form_view(f, p, cx));
        }
        col
    }

    fn google_form_view(&self, f: &GoogleForm, p: &Palette, cx: &mut Context<Self>) -> Div {
        let row = |label: &'static str, e: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().w(crate::theme::spx(130.)).flex_none().text_sm().text_color(p.muted).child(label))
                .child(div().flex_1().min_w_0().child(Input::new(e).small()))
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                match crate::modal::answer_for(&k.key, &k.modifiers, true) {
                    Some(crate::modal::Answer::Cancel) => {
                        cx.stop_propagation();
                        this.google_form = None;
                        cx.notify();
                    }
                    Some(crate::modal::Answer::Default) => {
                        cx.stop_propagation();
                        this.google_form_save(cx);
                    }
                    None => {}
                }
            }))
            .child(row(tr!("Client id"), &f.id))
            .child(row(tr!("Client secret"), &f.secret))
            .child(div().text_xs().text_color(p.muted).child(
                tr!("Empty client id: no Google sign-in (the env variable is used when set)."),
            ))
            .children(f.error.clone().map(|e| div().text_sm().text_color(p.danger).child(e)))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(Button::new("google-cancel").label(tr!("Cancel")).small().outline().on_click(
                        cx.listener(|this, _, _, cx| {
                            this.google_form = None;
                            cx.notify();
                        }),
                    ))
                    .child(
                        Button::new("google-save")
                            .label(tr!("Save"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.google_form_save(cx))),
                    ),
            )
    }

    /// In the edit form of a google account: sign in again.
    pub(crate) fn google_edit_row(&self, id: &str, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id = id.to_owned();
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(div().text_sm().text_color(p.muted).child(
                self.google_wait.clone().unwrap_or_else(|| tr!("Signed in with Google").into()),
            ))
            .child(
                Button::new("acct-edit-google")
                    .label(tr!("Sign in again"))
                    .small()
                    .outline()
                    .disabled(self.google_wait.is_some() || !self.google_ready())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_google_sign_in(GoogleTarget::Existing(id.clone()), cx)
                    })),
            )
            .into_any_element()
    }

    /// In the edit form of a gmail account with a password: switch to the google sign-in.
    pub(crate) fn google_switch_row(
        &self,
        id: &str,
        s: &crate::account_edit::ServerFields,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if s.pop.is_some() || !is_gmail_host(&s.imap_host_value(cx)) || !self.google_ready() {
            return None;
        }
        let id = id.to_owned();
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    Button::new("acct-edit-google-switch")
                        .label(tr!("Sign in with Google in stead"))
                        .small()
                        .outline()
                        .disabled(self.google_wait.is_some())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_google_sign_in(GoogleTarget::Existing(id.clone()), cx)
                        })),
                )
                .children(
                    self.google_wait
                        .clone()
                        .map(|w| div().text_sm().text_color(p.muted).child(w)),
                )
                .into_any_element(),
        )
    }
}

fn finish(
    this: &gpui::WeakEntity<Shell>,
    cx: &mut gpui::AsyncApp,
    target: GoogleTarget,
    res: Result<String, String>,
) {
    let _ = this.update(cx, |s, cx| s.google_done(target, res, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmail_is_known_by_address_and_host() {
        assert!(is_gmail_address(" Me@GMail.com"));
        assert!(is_gmail_address("x@googlemail.com"));
        assert!(!is_gmail_address("x@gmail.com.evil.org"));
        assert!(is_gmail_host("IMAP.gmail.com"));
        assert!(!is_gmail_host("imap.fastmail.com"));
    }
}
