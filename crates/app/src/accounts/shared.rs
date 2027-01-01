// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Shared mailboxes and the account that opens them.

use lang::tr;
use super::*;

impl Shell {
    /// The session of a shared mailbox: the handle of its owner for its address, the
    /// tokens and the state of the owner. None while the owner has no session.
    pub(super) fn owner_session(
        &self,
        owner: &str,
        address: &str,
    ) -> Option<(SessionHandle, TokenCache, SessionState)> {
        let (h, tokens, state) = if owner == self.active_id {
            (
                self.handle.clone()?,
                self.tokens.clone(),
                self.session.clone(),
            )
        } else {
            let o = self.others.iter().find(|o| o.id == owner)?;
            (o.handle.clone()?, o.tokens.clone(), o.session.clone())
        };
        // a shared mailbox of a shared mailbox is no thing
        if h.mailbox().is_some() {
            return None;
        }
        Some((h.for_mailbox(address)?, tokens, state))
    }

    /// Every shared mailbox gets the session of its owner again: after a start, a
    /// switch, or when the owner signed in (its handle and state change then).
    pub(crate) fn bind_shared_all(&mut self) {
        let shared_of = |kind: &settings::AccountKind| match kind {
            settings::AccountKind::Shared { owner, address } => {
                Some((owner.clone(), address.clone()))
            }
            _ => None,
        };
        let active = shared_of(&self.kind_of(&self.active_id))
            .and_then(|(owner, address)| self.owner_session(&owner, &address));
        if let Some((h, tokens, state)) = active {
            self.handle = Some(h);
            self.tokens = tokens;
            self.session = state;
        }
        for i in 0..self.others.len() {
            let Some((owner, address)) = shared_of(&self.others[i].kind) else {
                continue;
            };
            if let Some((h, tokens, state)) = self.owner_session(&owner, &address) {
                let o = &mut self.others[i];
                o.handle = Some(h);
                o.tokens = tokens;
                o.session = state;
            }
        }
    }

    /// "Open shared mailbox": asks the address, adds it as an account on the session of
    /// the open microsoft 365 account. The server says whether there is access.
    /// The account whose session opens a shared mailbox: the open one when it is
    /// microsoft 365, else the first that is. None: no microsoft 365 account at all
    /// (imap or outlook.com have no shared mailboxes).
    pub(crate) fn shared_owner(&self) -> Option<String> {
        let m365 = |k: &settings::AccountKind| matches!(k, settings::AccountKind::Microsoft);
        // an unused first account has no session, it can open nothing
        if m365(&self.kind_of(&self.active_id)) && !self.hidden_account(&self.active_id) {
            return Some(self.active_id.clone());
        }
        self.others
            .iter()
            .find(|o| m365(&o.kind) && !self.hidden_account(&o.id))
            .map(|o| o.id.clone())
    }

    /// The microsoft 365 accounts in the set order, with their address (lower case,
    /// empty while it never signed in).
    pub(crate) fn m365_accounts(&self) -> Vec<(String, String)> {
        self.ordered_accounts()
            .into_iter()
            .filter(|id| matches!(self.kind_of(id), settings::AccountKind::Microsoft))
            .map(|id| {
                let addr = if id == self.active_id {
                    self.account.as_ref().map(|a| a.1.clone())
                } else {
                    self.others
                        .iter()
                        .find(|o| o.id == id)
                        .map(|o| o.address.clone())
                };
                (id, addr.unwrap_or_default().to_ascii_lowercase())
            })
            .collect()
    }

    /// A shared mailbox on an account of an other domain (it was picked for you before
    /// you could choose) moves to the one account of its own domain. Only when exactly
    /// one account has that domain: no guessing.
    pub(crate) fn repair_shared_owners(&mut self, cx: &mut Context<Self>) {
        let domain = |a: &str| a.rsplit_once('@').map(|(_, d)| d.to_owned());
        let m365 = self.m365_accounts();
        let mut moves: Vec<(String, String)> = Vec::new();
        for a in &self.settings.accounts {
            let settings::AccountKind::Shared { owner, address } = &a.kind else {
                continue;
            };
            let Some(want) = domain(address) else {
                continue;
            };
            let owner_domain = m365
                .iter()
                .find(|(id, _)| id == owner)
                .and_then(|(_, ad)| domain(ad));
            // the owner never signed in yet: its domain is not known, leave it
            if owner_domain.is_none() || owner_domain.as_deref() == Some(want.as_str()) {
                continue;
            }
            let same: Vec<&String> = m365
                .iter()
                .filter(|(_, ad)| domain(ad).as_deref() == Some(want.as_str()))
                .map(|(id, _)| id)
                .collect();
            if let [only] = same.as_slice() {
                moves.push((a.id.clone(), (*only).clone()));
            }
        }
        if moves.is_empty() {
            return;
        }
        for (shared, owner) in &moves {
            tracing::info!("shared mailbox {shared} moves to account {owner}, its own domain");
            for o in self.others.iter_mut().filter(|o| &o.id == shared) {
                if let settings::AccountKind::Shared { owner: x, .. } = &mut o.kind {
                    *x = owner.clone();
                }
            }
        }
        let moved: Vec<String> = moves.iter().map(|(s, _)| s.clone()).collect();
        self.update_settings(
            move |s| {
                for (shared, owner) in &moves {
                    for a in s.accounts.iter_mut().filter(|a| &a.id == shared) {
                        if let settings::AccountKind::Shared { owner: x, .. } = &mut a.kind {
                            *x = owner.clone();
                        }
                    }
                }
            },
            cx,
        );
        // on the right session now, and its mail at once
        self.bind_shared_all();
        for id in moved {
            if let Some(i) = self.others.iter().position(|o| o.id == id) {
                self.sync_other(i, cx);
            }
        }
    }

    /// A shared mailbox the server does not know (ErrorInvalidUser): say so on screen,
    /// with its address and the account it goes through, not only in the log.
    pub(super) fn explain_shared_error(&mut self, id: &str, error: &str) {
        let settings::AccountKind::Shared { owner, address } = self.kind_of(id) else {
            return;
        };
        if !error.contains("ErrorInvalidUser") && !error.contains("ErrorNonExistentMailbox") {
            return;
        }
        let through = self.account_name(&owner);
        self.notice = Some(tr!(
            "{through} does not know the mailbox {address}: check the address, or add it through an other account", through = through, address = address));
    }

    /// "Add shared mailbox" through `owner`: the account whose session opens it.
    pub(crate) fn ask_shared_mailbox(
        &mut self,
        owner: Option<String>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = owner.or_else(|| self.shared_owner()) else {
            self.notice = Some(tr!("Shared mailboxes need a Microsoft 365 account").into());
            cx.notify();
            return;
        };
        let through = self.account_name(&owner);
        self.ask_text(
            tr!("Open shared mailbox"),
            tr!("The address of a mailbox you have full access to, opened through {through}.", through = through),
            "shared@contoso.com",
            tr!("Open"),
            move |s, address, cx| s.add_shared_mailbox(address, owner, cx),
            window,
            cx,
        );
    }

    fn add_shared_mailbox(&mut self, address: String, owner: String, cx: &mut Context<Self>) {
        let address = address.trim().to_ascii_lowercase();
        let kind = settings::AccountKind::Shared {
            owner: owner.clone(),
            address: address.clone(),
        };
        if !kind.is_valid() {
            self.notice = Some(tr!("\"{address}\" is no mail address", address = address));
            cx.notify();
            return;
        }
        let known = self.settings.accounts.iter().any(|a| {
            matches!(&a.kind, settings::AccountKind::Shared { address: x, owner: o }
                if *x == address && *o == owner)
        });
        if known {
            self.notice = Some(tr!("{address} is open already", address = address));
            cx.notify();
            return;
        }
        if self.settings.accounts.len() + 1 >= settings::MAX_ACCOUNTS {
            self.notice = Some(tr!("That is the most accounts in one window").into());
            return;
        }
        let id = format!("s{}", chrono::Utc::now().timestamp_millis());
        let dir = account_dir(&data_dir(self), &id);
        let database = dir.join("mail.db");
        let store = match open_cache(self, &database) {
            Ok(s) => s,
            Err(e) => {
                self.notice = Some(tr!("The mailbox can not be opened: {e}", e = format!("{:#}", e)));
                return;
            }
        };
        let entry = ExtraAccount {
            id: id.clone(),
            address: address.clone(),
            name: address.clone(),
            kind: kind.clone(),
        };
        self.update_settings(move |s| s.accounts.push(entry), cx);
        let mut rt = AccountRt {
            id,
            name: address.clone(),
            address,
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
        self.start_account_session(&mut rt, cx);
        tracing::info!("shared mailbox added on the session of {owner}");
        self.others.push(rt);
        self.refresh_mcp_accounts();
        // its folders now, not at the next round of the background sync
        let i = self.others.len() - 1;
        self.sync_other(i, cx);
        self.notice = Some(tr!("Shared mailbox added, its folders are loading").into());
        cx.notify();
    }
}
