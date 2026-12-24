// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Add, switch, remove and sign out a account.

use super::*;

impl Shell {
    /// A new account: its own folder, and a sign-in window for it.
    pub fn add_account(&mut self, cx: &mut Context<Self>) {
        self.add_account_of(settings::AccountKind::Microsoft, cx);
    }

    /// A new outlook.com (personal microsoft) account.
    pub fn add_personal_account(&mut self, cx: &mut Context<Self>) {
        self.add_account_of(settings::AccountKind::Personal, cx);
    }

    fn add_account_of(&mut self, kind: settings::AccountKind, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some("Demo mode: no accounts to add".into());
            return;
        }
        if self.settings.accounts.len() + 1 >= settings::MAX_ACCOUNTS {
            self.notice = Some("That is the most accounts in one window".into());
            return;
        }
        let id = format!("a{}", chrono::Utc::now().timestamp_millis());
        crate::org::forget_cache(&id);
        let dir = account_dir(&data_dir(self), &id);
        tracing::info!("adding account {id}: own profile, a sign-in window opens");
        // in the list before the session starts: that one looks up where its browser runs
        self.mark_for_gateway(&id, cx);
        let database = dir.join("mail.db");
        let store = match open_cache(self, &database) {
            Ok(s) => s,
            Err(e) => {
                self.notice = Some(format!("The account can not be made: {e:#}"));
                return;
            }
        };
        let entry = ExtraAccount {
            id: id.clone(),
            address: String::new(),
            name: String::new(),
            kind: kind.clone(),
        };
        self.update_settings(move |s| s.accounts.push(entry), cx);
        let mut rt = AccountRt {
            id,
            name: String::new(),
            address: String::new(),
            store: Arc::new(Mutex::new(store)),
            handle: None,
            tokens: TokenCache::default(),
            session: SessionState::Idle,
            profile: dir.join("browser-profile"),
            database,
            task: None,
            pump: None,
            syncing: false,
            last_full_tree: None,
            photo: None,
            unread_count: 0,
            kind,
            folders: Vec::new(),
            ranks: Default::default(),
        };
        // a new profile has no sign-in: the session opens the sign-in window itself
        self.start_account_session(&mut rt, cx);
        let new_id = rt.id.clone();
        self.others.push(rt);
        self.refresh_mcp_accounts();
        self.open_if_first(&new_id, cx);
        self.notice = Some("Sign in with the account in the window that opens".into());
        cx.notify();
    }

    /// Make another account the active one: swap its parts with the active ones.
    pub fn switch_account(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_id {
            return;
        }
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
        self.keep_group_scope(id, cx);
        self.forget_per_mail(id);
        // teams status and directory belong to one tenant: an other account starts clean,
        // late answers of the old one are dropped by the generation of the dots
        self.dots.reset();
        self.photos.forget_disk();
        self.account_gen = self.account_gen.wrapping_add(1);
        // the propose form holds ids of the old account
        self.propose_forget(None);
        self.proposal_moving = None;
        // a translation belongs to a mail of the old account, mail ids repeat
        self.mt_clear();
        // the mail tabs are of the old account, they go
        self.mail_tabs.clear();
        self.dir_cards = Default::default();
        // categories are per mailbox (an imap one has its own list), the first sync of
        // the new one loads them again
        self.categories.clear();
        // a mail in the undo send window keeps waiting: it knows its own account and
        // goes out trough that one, also after the switch
        let mut next = self.others.remove(i);
        // the kind of the open account, asked before active_id changes below (after it
        // the new account was found and the old one got its kind: the wrong badge)
        let current_kind = self
            .settings
            .accounts
            .iter()
            .find(|a| a.id == self.active_id)
            .map(|a| a.kind.clone())
            .unwrap_or_default();
        // the active account becomes a background one with its own parts
        let mut current = AccountRt {
            id: std::mem::replace(&mut self.active_id, next.id.clone()),
            name: self
                .account
                .as_ref()
                .map(|a| a.0.clone())
                .unwrap_or_default(),
            address: self
                .account
                .as_ref()
                .map(|a| a.1.clone())
                .unwrap_or_default(),
            store: std::mem::replace(&mut self.store, next.store.clone()),
            handle: std::mem::replace(&mut self.handle, next.handle.take()),
            tokens: std::mem::replace(&mut self.tokens, next.tokens.clone()),
            session: std::mem::replace(&mut self.session, next.session.clone()),
            profile: std::mem::replace(&mut self.paths.profile, next.profile.clone()),
            database: std::mem::replace(&mut self.paths.database, next.database.clone()),
            task: std::mem::replace(&mut self.session_task, next.task.take()),
            pump: std::mem::replace(&mut self.pump, next.pump.take()),
            syncing: false,
            // goes along with its account, else every switch reads the whole tree again
            last_full_tree: std::mem::replace(&mut self.last_full_tree, next.last_full_tree),
            photo: std::mem::replace(&mut self.account_photo, next.photo.take()),
            unread_count: 0,
            // the kind of the account that was open (the first one is microsoft)
            kind: current_kind,
            folders: std::mem::take(&mut self.folders),
            ranks: std::mem::take(&mut self.folder_ranks),
        };
        self.account =
            (!next.address.is_empty()).then(|| (next.name.clone(), next.address.clone()));
        current.unread_count = current.unread();
        self.others.push(current);
        // the open account reads a lot, the one that went to the back only syncs
        set_cache_background(&self.rt, &self.store, false);
        if let Some(o) = self.others.last() {
            set_cache_background(&self.rt, &o.store, true);
        }
        self.bind_shared_all();
        // everything that was about the other mailbox starts over
        self.selected_folder = None;
        self.selected_message = None;
        self.selection.clear();
        self.body = None;
        // the conversation too, ids can be the same in an other account
        self.thread.clear();
        self.search_results = None;
        self.filled.clear();
        self.refreshed.clear();
        self.cal = Default::default();
        // the account picked on People stays picked, its list loads again
        self.people = crate::people::PeopleState {
            account: self.people.account.take(),
            ..Default::default()
        };
        self.org = Default::default();
        self.reload_from_store();
        // every tree stays as it was: the one of the account that was open keeps its
        // state in its place, and the clicked one is open only when it was open (a
        // favorite of a closed account opens without the tree jumping open)
        if self.tree_open {
            let old = self.others.last().map(|o| o.id.clone()).unwrap_or_default();
            self.others_open.insert(old);
        }
        self.tree_open = self.others_open.remove(id);
        if self.inbox_id.is_some() && self.selected_folder != self.inbox_id {
            self.selected_folder = self.inbox_id.clone();
            self.reload_from_store();
        }
        if self.account_photo.is_none() && self.handle.is_some() {
            self.load_account_photo(cx);
        }
        // the mcp server reads every mailbox from its own cache, the open one changed
        self.refresh_mcp_accounts();
        self.reset_mailbox_forms(cx);
        // normally its outbox went at its Ready already, this is only a extra try
        let now_open = self.active_id.clone();
        self.flush_outbox_for(&now_open, cx);
        self.replay_pending(&now_open, cx);
        self.upload_local_drafts_for(&now_open, cx);
        // mails the server refused while this account was in the background open now
        self.open_refused_for(&now_open, cx);
        self.notice = Some(format!(
            "Now showing {}",
            self.account
                .as_ref()
                .map(|a| a.1.as_str())
                .unwrap_or("the other account")
        ));
        cx.notify();
    }

    /// Remove an extra account: its session stops, its folder (profile and cache) goes.
    pub fn remove_account(&mut self, id: String, cx: &mut Context<Self>) {
        if id == PRIMARY {
            return;
        }
        if id == self.active_id {
            // the next account that is in use, not always the first: with only imap
            // accounts that one is the hidden empty microsoft one
            let next = self
                .ordered_accounts()
                .into_iter()
                .find(|a| *a != id)
                .unwrap_or_else(|| PRIMARY.to_owned());
            self.switch_account(&next, cx);
        }
        if let Some(i) = self.others.iter().position(|o| o.id == id)
            && let Some(o) = self.others.get_mut(i)
        {
            if let Some(t) = o.task.take() {
                t.abort();
            }
            o.pump = None;
            self.others.remove(i);
            self.news_owner.retain(|_, o| *o != id);
            self.whole_folders.retain(|(o, _)| *o != id);
            self.push_forget(&id);
            let lost = self.drop_outbox_of(&id);
            self.drop_local_drafts_of(&id);
            // the pictures a reader kept in memory go too
            mail::attachments::forget_pictures();
            if lost > 0 {
                tracing::warn!("account removed with {lost} mail(s) still in its outbox");
            }
            self.refresh_mcp_accounts();
        }
        // asked before the settings forget on which gateway it runs
        let gateway = self.gateway_forget_job(self.gateway_target(&id), &id);
        // the search box may not show its mails and folders any more
        self.jump.forget_account(&id);
        let dir = account_dir(&data_dir(self), &id);
        // its secrets go with it
        vault::secret_delete(&imap_secret_name(&id));
        vault::secret_delete(&crate::server_session::google_secret_name(&id));
        let id2 = id.clone();
        self.update_settings(
            move |s| {
                s.accounts.retain(|a| a.id != id2);
                // off its gateway too, a later account with the same id may not end up there
                s.general.gateways = settings::with_account_on(&s.general.gateways, &id2, None);
                // its local rules and sender choices go with it
                s.local_mail.forget(&id2);
                // and it leaves its group
                s.account_groups = s.account_groups.without_account(&id2);
            },
            cx,
        );
        // the browser needs a moment to let go of its profile
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
            let res = std::fs::remove_dir_all(&dir);
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match res {
                    Ok(()) => "Account removed".into(),
                    Err(e) => format!("Account removed, its folder stayed: {e}"),
                });
                cx.notify();
            });
            // after that notice, else it was gone before somebody could read it
            if let Some(job) = gateway
                && let Some(e) = forget_failure(job).await
            {
                let _ = this.update(cx, |s, cx| {
                    s.notice = Some(format!(
                        "Account removed here, but its sign-in is still on the gateway: {e}"
                    ));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Ask, then remove the open added account and go back to the first one.
    pub(crate) fn ask_remove_active(&mut self, cx: &mut Context<Self>) {
        if !self.active_is_extra() {
            return;
        }
        let id = self.active_id.clone();
        let who = self
            .account
            .as_ref()
            .map(|(_, a)| a.clone())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "this account".into());
        tracing::info!("asking to remove account {id}");
        let text = self.remove_account_question(&id);
        self.ask(
            format!("Remove {who}?"),
            text,
            "Remove",
            true,
            move |s, cx| s.remove_account(id, cx),
            cx,
        );
        cx.notify();
    }

    /// "Remove this account" under the empty list of an account that was just added and
    /// never signed in (no folders in its cache yet). An account that only starts up
    /// again does not get it.
    pub(crate) fn cancel_account_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::component::button::Button> {
        use gpui_kit::component::Sizable as _;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        let waiting = !matches!(self.session, SessionState::Ready { .. });
        let never_synced = self.folders.is_empty();
        (self.active_is_extra() && waiting && never_synced && !self.demo).then(|| {
            Button::new("cancel-account")
                .label("Remove this account")
                .small()
                .danger().outline()
                .tooltip("Stop the sign-in and remove this account again")
                .on_click(cx.listener(|this, _, _, cx| this.ask_remove_active(cx)))
        })
    }

    /// Sign out a background microsoft 365 account: its session stops and its browser
    /// profile (the sign-in) goes. The account and its cache stay, Sign in brings it back.
    /// Asks first, like the sign out of the first account: its sign-in goes.
    pub(crate) fn sign_out_other(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_owned();
        let who = self.account_name(&id);
        self.ask(
            format!("Sign out of {who}?"),
            "This forgets the sign-in of this account on this computer, and on the gateway \
             when it runs there. Signing in again can ask for your password and a second \
             factor (code or app).",
            "Sign out",
            true,
            move |s, cx| s.sign_out_other_now(&id, cx),
            cx,
        );
    }

    fn sign_out_other_now(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(o) = self.others.iter_mut().find(|o| o.id == id) else {
            return;
        };
        if let Some(t) = o.task.take() {
            t.abort();
        }
        o.pump = None;
        o.handle = None;
        o.session = SessionState::Idle;
        tracing::info!("account {id}: signed out");
        let left = o.profile
            .exists()
            .then(|| std::fs::remove_dir_all(&o.profile).err())
            .flatten()
            .map(|e| format!("Could not remove the sign-in of that account: {e}"));
        self.notice = Some(left.clone().unwrap_or_else(|| "Signed out".into()));
        self.sign_out_on_gateway(id, left, cx);
        cx.notify();
    }

    /// The gateway this account runs on, None when its browser is on this computer.
    pub(crate) fn gateway_target(&self, id: &str) -> Option<session::remote::GatewayTarget> {
        if self.demo {
            return None;
        }
        crate::gateway::target_for(&self.settings.general, id, &self.account_name(id))
    }

    /// The browser profile with the sign-in is on the gateway, so it has to go there. The
    /// session here must be stopped before.
    fn gateway_forget_job(
        &self,
        target: Option<session::remote::GatewayTarget>,
        id: &str,
    ) -> Option<tokio::task::JoinHandle<anyhow::Result<()>>> {
        let target = target?;
        let label = id.to_owned();
        Some(self.rt.spawn(async move { session::remote::forget_on_gateway(&target, &label).await }))
    }

    /// Sign out of an account on a gateway. When it fails the user hears that the sign-in
    /// is still there. `left` is what went wrong on this computer, it stays in the notice.
    pub(crate) fn sign_out_on_gateway(&mut self, id: &str, left: Option<String>, cx: &mut Context<Self>) {
        let Some(job) = self.gateway_forget_job(self.gateway_target(id), id) else {
            return;
        };
        self.notice = Some("Signing out on the gateway...".into());
        cx.spawn(async move |this, cx| {
            let failed = forget_failure(job).await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match (failed, left) {
                    (None, None) => "Signed out, also on the gateway".into(),
                    (None, Some(l)) => format!("Signed out on the gateway. {l}"),
                    (Some(e), None) => {
                        format!("Signed out here, but the sign-in is still on the gateway: {e}")
                    }
                    (Some(e), Some(l)) => format!("{l}. It is also still on the gateway: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Start the session of a background account again (after a failed sign-in),
    /// with the browser in view.
    pub(crate) fn sign_in_again(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
        let mut rt = self.others.remove(i);
        if let Some(t) = rt.task.take() {
            t.abort();
        }
        rt.pump = None;
        // empty address: the session starts with its window in view
        let address = std::mem::take(&mut rt.address);
        tracing::info!("account {id}: sign in again");
        self.start_account_session(&mut rt, cx);
        rt.address = address;
        rt.session = SessionState::Starting;
        self.others.insert(i, rt);
        cx.notify();
    }
}

/// Why the gateway did not forget the sign-in, None when it did.
async fn forget_failure(job: tokio::task::JoinHandle<anyhow::Result<()>>) -> Option<String> {
    let why = match job.await {
        Ok(Ok(())) => return None,
        Ok(Err(e)) => format!("{e:#}"),
        Err(e) => e.to_string(),
    };
    tracing::warn!("a sign-in stayed on the gateway: {why}");
    Some(why)
}
