// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Save, test, remove and use a gateway.

use lang::tr;
use super::*;

impl Shell {
    pub(super) fn add_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = settings::new_gateway(&self.settings.general.gateways) else {
            if let Some(f) = self.gateway_form.as_mut() {
                f.error = Some(tr!("That is the most, {n} gateways", n = MAX_GATEWAYS));
            }
            cx.notify();
            return;
        };
        // a id can come back after a remove or a reset, no old password with it
        crate::gateway::delete_password(&g.id);
        let section = new_section(&g, true, window, cx);
        let id = g.id.clone();
        self.update_settings(move |s| s.general.gateways.push(g), cx);
        if let Some(f) = self.gateway_form.as_mut() {
            f.error = None;
            f.sections.push(section);
        }
        self.focus_gateway_stats(id, cx);
    }

    pub(super) fn save_gateway(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sec) = self.gateway_section(id) else {
            return;
        };
        let t = typed(sec, cx);
        let list = self.settings.general.gateways.clone();
        let Some(saved) = list.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let result = parse_form(&t, &saved, &list).and_then(|new| {
            if new.address.is_empty() {
                // all fields cleared: no gateway here anymore, its password goes too
                crate::gateway::delete_password(id);
            } else if t.password.is_empty()
                && !saved.address.is_empty()
                && !same_server(&new, &saved)
            {
                return Err(lang::text(PASSWORD_AGAIN).into());
            } else if !t.password.is_empty() {
                crate::gateway::set_password(id, &t.password)
                    .map_err(|e| tr!("The password could not go in the keyring: {e}", e = e))?;
            } else if !new.address.is_empty() && crate::gateway::password_of(id).is_none() {
                return Err(tr!("Fill in the password of the gateway user").into());
            }
            Ok(new)
        });
        match result {
            Ok(new) => {
                let password_changed = !t.password.is_empty() && !new.address.is_empty();
                let new_list: Vec<Gateway> = list
                    .iter()
                    .map(|g| if g.id == id { new.clone() } else { g.clone() })
                    .collect();
                let moved =
                    self.apply_gateways(&list, new_list, password_changed.then_some(id), cx);
                let text = match moved {
                    0 => tr!("Saved").to_owned(),
                    1 => tr!("Saved, 1 account connects again").to_owned(),
                    n => tr!("Saved, {n} accounts connect again", n = n),
                };
                if let Some(s) = self.gateway_section_mut(id) {
                    s.error = None;
                    s.ok = Some(text);
                    // the password is in the keyring now, a empty field keeps it
                    if password_changed {
                        s.password.update(cx, |st, cx| {
                            st.set_value("", window, cx);
                            st.set_placeholder(lang::text(PASSWORD_SAVED), window, cx);
                        });
                    }
                }
                self.notice = Some(tr!("Gateway saved").into());
                // the address can be new, ask the right machine for the numbers
                self.focus_gateway_stats(id.to_owned(), cx);
            }
            Err(e) => {
                if let Some(s) = self.gateway_section_mut(id) {
                    s.ok = None;
                    s.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    /// The typed values as a target, the typed password or else the saved one.
    fn gateway_target_of_form(
        &self,
        id: &str,
        cx: &Context<Self>,
    ) -> Result<GatewayTarget, String> {
        let sec = self.gateway_section(id).ok_or(tr!("No form"))?;
        let t = typed(sec, cx);
        if t.address.is_empty() {
            return Err(tr!("Fill in the address of the gateway first").into());
        }
        let all = &self.settings.general.gateways;
        let saved = all
            .iter()
            .find(|g| g.id == id)
            .cloned()
            .unwrap_or_else(|| Gateway {
                id: id.to_owned(),
                ..Gateway::default()
            });
        let g = parse_form(&t, &saved, all)?;
        let password = if t.password.is_empty() {
            // Test sends it too, so the same rule as Save
            if !saved.address.is_empty() && !same_server(&g, &saved) {
                return Err(lang::text(PASSWORD_AGAIN).into());
            }
            crate::gateway::password_of(id).ok_or(tr!("Fill in the password of the gateway user"))?
        } else {
            t.password
        };
        Ok(GatewayTarget {
            address: g.address,
            fingerprint: g.fingerprint,
            user: g.user,
            password: session::Secret::new(password),
            client: String::new(),
            account: String::new(),
        })
    }

    /// Sign in on the gateway without starting a browser: address, certificate and
    /// password checked in one go, before any account moves there.
    pub(super) fn test_gateway(&mut self, id: &str, cx: &mut Context<Self>) {
        let target = self.gateway_target_of_form(id, cx);
        let Some(s) = self.gateway_section_mut(id) else {
            return;
        };
        s.ok = None;
        let target = match target {
            Ok(t) => t,
            Err(e) => {
                s.error = Some(e);
                cx.notify();
                return;
            }
        };
        s.error = None;
        s.testing = true;
        let task = self
            .rt
            .spawn(async move { session::remote::probe(&target).await });
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |sh, cx| {
                // closed or removed in the mean time: nothing to show
                let Some(s) = sh.gateway_section_mut(&id) else {
                    return;
                };
                s.testing = false;
                match outcome {
                    Ok(Ok(())) => {
                        s.ok = Some(tr!("The gateway answers and the sign-in works").into());
                    }
                    Ok(Err(e)) => s.error = Some(e.to_string()),
                    Err(e) => s.error = Some(tr!("The test stopped: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn remove_gateway(&mut self, id: &str, cx: &mut Context<Self>) {
        let was_default = self.settings.general.default_gateway.as_deref() == Some(id);
        let old = self.settings.general.gateways.clone();
        let new: Vec<Gateway> = old.iter().filter(|g| g.id != id).cloned().collect();
        let moved = self.apply_gateways(&old, new, None, cx);
        // the password only after the settings are changed, a failed save keeps both
        crate::gateway::delete_password(id);
        if let Some(f) = self.gateway_form.as_mut() {
            f.sections.retain(|s| s.id != id);
            f.error = None;
        }
        if self.gateway_stats.gateway_id.as_deref() == Some(id) {
            self.gateway_stats.gateway_id = None;
        }
        self.start_gateway_stats(cx);
        let mut text = match moved {
            0 => tr!("Gateway removed").to_owned(),
            n => tr!("Gateway removed, {n} account(s) connect from here again", n = n),
        };
        if was_default {
            text.push_str(match self.settings.general.default_gateway.as_deref() {
                Some(_) => tr!(". Pick the default gateway for new accounts again"),
                None => tr!(". New accounts connect from here"),
            });
        }
        self.notice = Some(text);
        cx.notify();
    }

    pub(super) fn set_default_gateway(&mut self, id: String, cx: &mut Context<Self>) {
        self.update_settings(move |s| s.general.default_gateway = Some(id), cx);
        cx.notify();
    }

    /// Put a account on gateway `to`, or None: its browser runs here.
    pub(super) fn set_account_gateway(&mut self, account: String, to: Option<String>, cx: &mut Context<Self>) {
        let old = self.settings.general.gateways.clone();
        let new = settings::with_account_on(&old, &account, to.as_deref());
        self.apply_gateways(&old, new, None, cx);
        cx.notify();
    }

    /// "Add Microsoft 365 account": with a default gateway set up, ask first where the
    /// sign-in runs. The switch under the buttons was easy to miss, the browser just opened.
    pub(crate) fn add_account_asking(&mut self, cx: &mut Context<Self>) {
        let target = self
            .settings
            .general
            .default_gateway()
            .filter(|g| !g.address.is_empty())
            .map(|g| (g.shown_name(), g.address.clone()));
        let Some((name, host)) = target.filter(|_| !self.demo) else {
            self.add_account(cx);
            return;
        };
        let which = if name == host {
            host
        } else {
            format!("{name}, {host}")
        };
        self.ask_choice(
            tr!("Where should this account sign in?"),
            tr!(
                "Through the gateway ({which}): its sign-in window and connection run on the gateway machine. \
                 For a tenant that only lets in a managed device or the company network.\n\n\
                 On this computer: the connection runs here, like your other accounts.", which = which
            ),
            tr!("On this computer"),
            tr!("Through the gateway"),
            false,
            |s, via_gateway, cx| {
                s.new_via_gateway = via_gateway;
                s.add_account(cx);
                cx.notify();
            },
            cx,
        );
    }

    /// A new account (added, or the first one from the welcome popup) goes on the
    /// default gateway when that was picked; before its session starts, that one reads
    /// the list.
    pub(crate) fn mark_for_gateway(&mut self, id: &str, cx: &mut Context<Self>) {
        let g = &self.settings.general;
        let Some(target) = g
            .default_gateway()
            .filter(|d| !d.address.is_empty())
            .map(|d| d.id.clone())
        else {
            return;
        };
        if !self.new_via_gateway
            || g.gateways
                .iter()
                .any(|x| x.accounts.iter().any(|a| a == id))
        {
            return;
        }
        let id = id.to_owned();
        tracing::info!("account {id}: its browser runs on gateway {target}");
        self.update_settings(
            move |s| {
                s.general.gateways =
                    settings::with_account_on(&s.general.gateways, &id, Some(target.as_str()))
            },
            cx,
        );
    }

    /// Save, and start the session again of every account whose browser moves.
    /// `new_password_on`: the gateway that got a new password, its accounts sign in
    /// again too. Gives how many accounts got a new session.
    fn apply_gateways(
        &mut self,
        old: &[Gateway],
        new: Vec<Gateway>,
        new_password_on: Option<&str>,
        cx: &mut Context<Self>,
    ) -> usize {
        let ids: Vec<String> = self
            .gateway_candidates()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|acc| {
                let (was, is) = (
                    settings::gateway_for(old, acc),
                    settings::gateway_for(&new, acc),
                );
                target_key(was) != target_key(is)
                    || is.is_some_and(|g| new_password_on == Some(g.id.as_str()))
            })
            .collect();
        self.update_settings(move |s| s.general.gateways = new, cx);
        let moved = ids.len();
        for id in ids {
            self.restart_session_of(&id, cx);
        }
        moved
    }

    /// A account's session again with the current settings, its address kept.
    fn restart_session_of(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_id {
            self.start_session(cx);
            return;
        }
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
        let mut rt = self.others.remove(i);
        if let Some(t) = rt.task.take() {
            t.abort();
        }
        rt.pump = None;
        tracing::info!("account {id}: session again for the gateway setting");
        self.start_account_session(&mut rt, cx);
        self.others.insert(i, rt);
    }
}
