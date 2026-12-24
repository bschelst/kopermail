// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the keys start beyond reading: writing a mail (reply, forward, new) and the
//! gateway screen. The editor itself runs in the loop of main, it needs the terminal.

use mail::ComposeKind;
use settings::Gateway;

use crate::accounts;
use crate::app::{App, Confirm, EditJob, Focus};
use crate::compose::{self, Job};
use crate::gateways::{self, Screen};
use crate::text;

#[derive(Clone, Copy)]
pub enum Write {
    New,
    Reply,
    ReplyAll,
    Forward,
}

impl App {
    /// A new mail to `to`, from a contact or a mailto link.
    pub(crate) fn mail_to(&mut self, to: String) {
        let text = crate::compose::template(&[to], &[], "", None);
        self.overlay = None;
        self.start_compose(crate::compose::Job { kind: mail::ComposeKind::New, text });
    }

    /// A click on a link: the browser for a web address, a new mail for a mail address.
    pub(crate) fn open_link(&mut self, url: &str) {
        match crate::doc::target(url) {
            Some(crate::doc::Target::Web(u)) => {
                crate::attach::launch(std::path::Path::new(&u));
                self.status = format!("opened in the browser: {}", crate::text::one_line(&u));
            }
            Some(crate::doc::Target::Mail(a)) => self.mail_to(a),
            None => self.status = "this link is not opened (only web and mail addresses)".into(),
        }
    }

    /// The mail the user means: the open one in the reader, else the selected one.
    pub(crate) fn current_mail(&self) -> Option<outlook_core::MessageSummary> {
        let id = match (&self.reading, self.focus) {
            (Some(r), Focus::Reader) => Some(r.id.clone()),
            _ => self.msg_state.selected().and_then(|i| self.messages.get(i)).map(|m| m.id.clone()),
        }?;
        self.messages.iter().find(|m| m.id == id).cloned()
    }

    pub fn write(&mut self, what: Write) {
        if self.confirm.is_some() || self.edit.is_some() {
            return;
        }
        let kind = match what {
            Write::New => ComposeKind::New,
            _ => {
                let Some(m) = self.current_mail() else {
                    self.status = "select a mail first".into();
                    return;
                };
                match what {
                    Write::Reply => ComposeKind::Reply(m.id),
                    Write::ReplyAll => ComposeKind::ReplyAll(m.id),
                    _ => ComposeKind::Forward(m.id),
                }
            }
        };
        let needs_people = matches!(kind, ComposeKind::Reply(_) | ComposeKind::ReplyAll(_));
        match (&self.engine, needs_people) {
            (Some(e), true) => {
                if !matches!(self.session, outlook_core::SessionState::Ready { .. }) {
                    self.status = "the session is not ready yet".into();
                    return;
                }
                let me = self.account().map(|a| a.address.clone()).unwrap_or_default();
                self.status = "getting the people for the reply".into();
                e.prepare(kind, me);
            }
            // the demo, a forward or a new mail: nothing to ask the server
            _ => {
                let to = match (&kind, needs_people) {
                    (ComposeKind::Reply(id) | ComposeKind::ReplyAll(id), true) => self
                        .messages
                        .iter()
                        .find(|m| m.id == *id)
                        .map(|m| vec![outlook_core::address_line("", &m.from_address)])
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                self.prepared(kind, Ok((to, Vec::new())));
            }
        }
    }

    /// The people are known: the editor can open.
    pub fn prepared(&mut self, kind: ComposeKind, result: Result<(Vec<String>, Vec<String>), String>) {
        let (to, cc) = match result {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("reply not started: {}", text::one_line(&e));
                return;
            }
        };
        let original = match &kind {
            ComposeKind::New => None,
            ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) | ComposeKind::Forward(id) => {
                Some(id.clone())
            }
        };
        let summary = original
            .as_ref()
            .and_then(|id| self.messages.iter().find(|m| m.id == *id).cloned());
        let subject = compose::subject_for(&kind, summary.as_ref().map(|m| m.subject.as_str()).unwrap_or(""));
        let quote = original.map(|id| {
            self.store
                .as_ref()
                .and_then(|s| s.lock().ok()?.body(&id).ok().flatten())
                .map(|b| text::body_text(&b))
                .unwrap_or_else(|| "(the original is not in the cache, it goes along anyway)".into())
        });
        let mut text = compose::template(&to, &cc, &subject, quote.as_deref());
        // a reply the assistant drafted goes where the user writes
        if let Some(t) = self.reply_text.take() {
            text = text.replacen("Attach: \n\n", &format!("Attach: \n\n{}\n", t.trim()), 1);
        }
        self.start_compose(Job { kind, text });
    }

    /// The editor closed. A mail goes to the confirm box, a gateway is saved.
    pub fn edited(&mut self, job: EditJob, result: anyhow::Result<String>) {
        let text = match result {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("editor: {}", text::one_line(&format!("{e:#}")));
                return;
            }
        };
        match job {
            EditJob::Mail(j) => {
                if text == j.text {
                    // nothing changed in the editor: back in the form
                    self.form = Some(Box::new(crate::form::Form::from_text(j.kind, &text)));
                    self.status = "nothing changed in the editor".into();
                    return;
                }
                self.check_mail(j.kind, text);
            }
            EditJob::Gateway { gateway, .. } => self.gateway_edited(gateway, &text),
            EditJob::Event { job, .. } => self.event_edited(job, &text),
            EditJob::Contact { job, .. } => self.contact_edited(job, &text),
        }
    }

    /// A written mail (form or editor) checked and shown in the confirm box.
    pub(crate) fn check_mail(&mut self, kind: ComposeKind, text: String) {
                // "jan" in To becomes the one person of the cache that it matches
                let (text, unclear) = compose::complete_people(&text, |p| self.suggest(p));
                let (written, problem) = match compose::parse(&text) {
                    Ok(w) if w.people() == 0 => (None, Some("there is nobody in To, Cc or Bcc".into())),
                    Ok(w) => {
                        let warn = compose::warning(&w);
                        (Some(w), warn)
                    }
                    Err(e) => (None, Some(format!("{e:#}"))),
                };
                let problem = match (problem, unclear) {
                    (Some(p), Some(u)) => Some(format!("{p}. {u}")),
                    (p, u) => p.or(u),
                };
                self.status.clear();
                self.confirm = Some(Confirm {
                    kind,
                    text,
                    written,
                    problem,
                    sending: false,
                });
    }

    /// y on the confirm box.
    pub fn send_confirmed(&mut self) {
        let Some(c) = self.confirm.as_mut() else { return };
        let Some(w) = &c.written else { return };
        if c.sending {
            return;
        }
        if self.demo {
            let n = w.people();
            let who = if n == 1 { "1 person".to_owned() } else { format!("{n} people") };
            self.status = format!("demo: not sent, it would go to {who}");
            self.confirm = None;
            return;
        }
        let Some(e) = &self.engine else {
            self.status = "no session, nothing sent".into();
            return;
        };
        let draft = match w.draft() {
            Ok(d) => d,
            Err(err) => {
                c.problem = Some(format!("{err:#}"));
                return;
            }
        };
        c.sending = true;
        self.status = "sending".into();
        // a draft from the Drafts folder goes out as that draft, no second copy stays
        e.send(c.kind.clone(), draft, self.draft.clone());
    }

    pub fn sent(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.confirm = None;
                self.form_back = None;
                // a draft that went out is no draft anymore: the Drafts list gets it right
                if self.draft.take().is_some() {
                    self.sync();
                }
                self.status = format!("sent {}", chrono::Local::now().format("%H:%M"));
            }
            Err(e) => {
                if let Some(c) = self.confirm.as_mut() {
                    c.sending = false;
                    c.problem = Some(format!("not sent: {}", text::one_line(&e)));
                }
                self.status = "not sent, it may be in Drafts. y tries again".into();
            }
        }
    }

    /// People of the cache whose name or address starts with `prefix`.
    pub(crate) fn suggest(&self, prefix: &str) -> Vec<String> {
        self.store
            .as_ref()
            .and_then(|s| s.lock().ok()?.suggest_addresses(prefix, 20).ok())
            .unwrap_or_default()
    }

    /// e on the confirm box: back in the editor with what was written.
    pub fn edit_again(&mut self) {
        if let Some(c) = self.confirm.take_if(|c| !c.sending) {
            // back in the form as it was, else a form of what the editor gave
            let form = match self.form_back.take() {
                Some(f) => f,
                None => Box::new(crate::form::Form::from_text(c.kind, &c.text)),
            };
            self.form = Some(form);
        }
    }

    pub fn drop_mail(&mut self) {
        if self.confirm.take_if(|c| !c.sending).is_some() {
            self.form_back = None;
            // a draft stays in Drafts as it was, only what was typed now is gone
            self.status = if self.draft.take().is_some() {
                "changes dropped, the draft stays as it was".into()
            } else {
                "mail dropped".into()
            };
        }
    }

    // ---- gateways ----

    pub fn open_gateways(&mut self) {
        if self.demo {
            self.status = "demo: the gateways are not shown".into();
            return;
        }
        let s = match settings::default_path() {
            Ok(p) => settings::load(&p),
            Err(e) => {
                self.status = format!("no settings: {e}");
                return;
            }
        };
        self.gateways = Some(Screen::open(&s));
    }

    /// Esc on the gateway screen. After a change the accounts are read again and the
    /// session restarts on its new way in.
    pub fn close_gateways(&mut self) {
        let Some(screen) = self.gateways.take() else { return };
        if !screen.changed {
            return;
        }
        let s = match settings::default_path() {
            Ok(p) => settings::load(&p),
            Err(_) => return,
        };
        self.accounts = accounts::list(&s, &self.data);
        let at = self.active.min(self.accounts.len().saturating_sub(1));
        self.switch(at);
        self.status = "gateways saved, the session starts again".into();
    }

    pub fn edit_gateway(&mut self, new: bool) {
        let Some(s) = self.gateways.as_ref() else { return };
        let g = if new {
            match s.added() {
                Some(g) => g,
                None => {
                    self.status = format!("{} gateways is the most", settings::MAX_GATEWAYS);
                    return;
                }
            }
        } else {
            match s.selected() {
                Some(g) => g.clone(),
                None => return,
            }
        };
        let text = gateways::form(&g, &self.accounts);
        self.edit = Some(EditJob::Gateway { gateway: g, text });
    }

    fn gateway_edited(&mut self, g: Gateway, text: &str) {
        let Some(s) = self.gateways.as_mut() else { return };
        let result = gateways::parse_form(text, &g, &s.list, &self.accounts).and_then(|out| {
            let mut list = s.list.clone();
            // an account is on one gateway at most: it leaves the others
            for other in list.iter_mut().filter(|x| x.id != out.id) {
                other.accounts.retain(|a| !out.accounts.contains(a));
            }
            match list.iter_mut().find(|x| x.id == out.id) {
                Some(x) => *x = out,
                None => list.push(out),
            }
            s.save(list)
        });
        self.status = match result {
            Ok(()) => format!("gateway {} saved", g.id),
            Err(e) => format!("not saved: {}", text::one_line(&format!("{e:#}"))),
        };
    }

    pub fn gateway_test(&mut self) {
        let Some(s) = self.gateways.as_mut() else { return };
        if let Some(g) = s.selected().cloned() {
            s.test(&g, &self.rt, &self.tx);
            self.status = format!("testing {}", g.shown_name());
        }
    }

    /// a: the account on screen goes on the selected gateway, or off it again.
    pub fn gateway_toggle_account(&mut self) {
        let account = self.account().map(|a| a.id.clone());
        let Some(s) = self.gateways.as_mut() else { return };
        let (Some(g), Some(account)) = (s.selected().cloned(), account) else { return };
        self.status = match s.toggle_account(&g.id, &account) {
            Ok(true) => format!("{account} now goes through {}", g.shown_name()),
            Ok(false) => format!("{account} now signs in on this machine"),
            Err(e) => format!("not saved: {e:#}"),
        };
    }

    /// d: the first press arms, the second deletes.
    pub fn gateway_delete(&mut self) {
        let Some(s) = self.gateways.as_mut() else { return };
        let Some(g) = s.selected().cloned() else { return };
        if s.delete_armed.as_deref() != Some(g.id.as_str()) {
            s.delete_armed = Some(g.id.clone());
            self.status = format!("press d again to delete {}", g.shown_name());
            return;
        }
        s.delete_armed = None;
        self.status = match s.delete(&g.id) {
            Ok(()) => format!("{} deleted", g.shown_name()),
            Err(e) => format!("not deleted: {e:#}"),
        };
    }

    /// Enter on the password line.
    pub fn gateway_password_done(&mut self) {
        let Some(s) = self.gateways.as_mut() else { return };
        let Some((id, pw)) = s.password.take() else { return };
        self.status = match s.set_password(&id, &pw) {
            Ok(()) => "password in the keyring, t tests it".into(),
            Err(e) => format!("{e:#}"),
        };
    }
}
