// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Start, stop and sign out a account, and what its session tells.

use lang::tr;
use super::*;

/// What the bar says about the sign-in window that stays open.
fn window_stays_text(name: &str, minimized: bool) -> String {
    if minimized {
        tr!("{name}: leave the minimized browser window open, it keeps you signed in", name = name)
    } else {
        tr!("{name}: leave the browser window of the sign-in open, it keeps you signed in", name = name)
    }
}

impl Shell {
    pub fn start_session(&mut self, cx: &mut Context<Self>) {
        self.start_session_with(false, cx);
    }

    /// The session of the open account again, its browser window in view for the
    /// sign-in (the Sign in button of the banner: the old window was closed or hidden).
    pub(crate) fn start_session_in_view(&mut self, cx: &mut Context<Self>) {
        self.start_session_with(true, cx);
    }

    fn start_session_with(&mut self, in_view: bool, cx: &mut Context<Self>) {
        // the render browser starts with the first opened mail, not here
        if self.demo {
            self.notice = Some(tr!("Demo mode, there is no account to sign in to").into());
            return;
        }
        // a shared mailbox has no sign-in of its own: it uses its owner's session
        if matches!(
            self.kind_of(&self.active_id),
            settings::AccountKind::Shared { .. }
        ) {
            self.bind_shared_all();
            self.notice = Some(tr!("A shared mailbox uses the session of its account").into());
            cx.notify();
            return;
        }
        // imap and pop log in to their own server, not trough the microsoft browser.
        // "Sign in" in the status bar opened a microsoft login for them and the
        // account never came back
        if self.kind_of(&self.active_id).is_mail_server() {
            let id = self.active_id.clone();
            self.notice = Some(tr!("Connecting to the mail server again").into());
            self.reconnect_account(&id, None, cx);
            cx.notify();
            return;
        }
        // its profile is deleted right now, a browser on it would lose its sign-in
        if self.removing_first && self.active_id == crate::accounts::PRIMARY {
            self.notice = Some(tr!("This account is being removed, add a new one in Settings > Accounts").into());
            cx.notify();
            return;
        }
        if self.still_signing_out(&self.active_id.clone(), cx) {
            return;
        }
        self.stop_session();
        // the first account remembers its address in the settings, another one has it
        let account_hint = if self.active_id == crate::accounts::PRIMARY {
            self.settings.general.account.clone()
        } else {
            self.account.as_ref().map(|a| a.1.clone())
        }
        .filter(|a| !a.is_empty());
        let gateway = crate::gateway::target_for(
            &self.settings.general,
            &self.active_id,
            &self.account_name(&self.active_id),
        );
        // never signed in, or signed out: a hidden browser can only wait there for
        // nothing, so the window comes at once. The profile of a gateway is not here,
        // there only a missing address tells it
        let fresh = match &gateway {
            Some(_) => account_hint.is_none(),
            None => !self.paths.profile.exists(),
        };
        let in_view = in_view || (fresh && self.settings.general.headless);
        if in_view {
            tracing::info!("sign-in window opens now (new account: {fresh})");
        }
        let cfg = SessionConfig {
            start_url: None,
            browser: self.settings.general.browser.clone(),
            profile_dir: self.paths.profile.clone(),
            headless: self.settings.general.headless && !in_view,
            account_hint,
            // the name for the bar in a sign-in window
            account_name: self
                .custom_label(&self.active_id)
                .or_else(|| self.account.as_ref().map(|a| a.0.clone()))
                .filter(|n| !n.is_empty()),
            sign_in_window: in_view,
            label: self.active_id.clone(),
            gateway,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let tokens = self.tokens.clone();
        let (handle, commands) = session::handle();
        self.handle = Some(handle);
        self.auto_synced = false;
        self.session_task = Some(self.rt.spawn(async move {
            if let Err(e) = session::run(cfg, tokens, tx, commands).await {
                tracing::error!("session ended: {e:#}");
            }
        }));
        // tokio channels do not need the tokio runtime to receive, so gpui can await it directly
        // events go by account: after a switch this session can be a background one
        let id = self.active_id.clone();
        self.pump = Some(cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                let alive = this.update(cx, |shell, cx| {
                    shell.account_event(&id, ev, cx);
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    pub fn stop_session(&mut self) {
        if let Some(t) = self.session_task.take() {
            t.abort();
        }
        self.pump = None;
        self.handle = None;
        self.tokens.clear();
        self.session = SessionState::Idle;
    }

    /// Sign out asks first: it forgets the browser profile and signing in again
    /// often needs the second factor. The dialog comes up on the next notify.
    pub fn sign_out(&mut self) {
        self.sign_out_asked = true;
    }

    /// the confirm of sign out, the yes button does the real work
    pub(super) fn ask_sign_out(&mut self, cx: &mut Context<Self>) {
        self.ask(
            tr!("Sign out?"),
            tr!("This forgets the sign-in on this computer, and on the gateway when the account \
             runs there. Signing in again can ask for your password and a second factor \
             (code or app)."),
            tr!("Sign out"),
            true,
            |s, cx| {
                s.sign_out_now(cx);
                cx.notify();
            },
            cx,
        );
    }

    /// Forget the browser profile too, next start asks to sign in again.
    fn sign_out_now(&mut self, cx: &mut Context<Self>) {
        self.stop_session();
        let id = self.active_id.clone();
        let profile = self.paths.profile.clone();
        self.forget_sign_in(&id, profile, cx);
        self.endpoints.clear();
    }

    /// The browser window that stays looked like something that was forgotten.
    pub(crate) fn tell_window_stays(&mut self, id: &str, minimized: bool) {
        let name = self.account_name(id);
        let text = window_stays_text(&name, minimized);
        self.status_log.say(name, text);
    }

    pub(crate) fn on_session_event_pub(&mut self, ev: SessionEvent, cx: &mut Context<Self>) {
        self.on_session_event(ev, cx);
    }

    fn on_session_event(&mut self, ev: SessionEvent, cx: &mut Context<Self>) {
        match ev {
            SessionEvent::State(s) => {
                let ready = matches!(s, SessionState::Ready { .. });
                self.session = s;
                if ready {
                    self.sign_in_hidden.remove(&self.active_id);
                }
                self.repair_shared_owners(cx);
                self.bind_shared_all();
                // the calendar said "not signed in": now it can load
                if ready {
                    let id = self.active_id.clone();
                    self.flush_outbox_for(&id, cx);
                    self.replay_pending(&id, cx);
                    self.upload_local_drafts_for(&id, cx);
                }
                if ready && self.view == View::Calendar && self.cal.error.is_some() {
                    self.load_calendar(false, cx);
                }
                if ready && self.account.is_none() {
                    self.server(
                        tr!("Reading the account"),
                        |h| async move { mail::me(&h).await },
                        |shell, who, cx| {
                            let addr = who.1.trim().to_ascii_lowercase();
                            if shell.active_id == crate::accounts::PRIMARY
                                && mail::bare_address(&addr).is_some()
                                && shell.settings.general.account.as_deref() != Some(addr.as_str())
                            {
                                shell.update_settings(|s| s.general.account = Some(addr), cx);
                            }
                            shell.account = Some(who);
                            shell.load_account_photo(cx);
                        },
                        cx,
                    );
                }
                if ready && !self.auto_synced {
                    self.auto_synced = true;
                    self.start_sync(crate::sync::AUTO_SYNC_DELAY, cx);
                    self.start_sync_timer(cx);
                    self.prefetch_pages(cx);
                }
            }
            SessionEvent::Endpoint(ep) => {
                if self.endpoints.len() < MAX_ENDPOINTS {
                    self.endpoints.insert(ep);
                }
            }
            SessionEvent::WindowStays { minimized } => {
                self.tell_window_stays(&self.active_id.clone(), minimized);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_only_called_minimized_when_it_is() {
        assert!(window_stays_text("Work", true).contains("minimized"));
        let open = window_stays_text("Work", false);
        assert!(!open.contains("minimized") && open.starts_with("Work: "), "{open}");
    }
}
