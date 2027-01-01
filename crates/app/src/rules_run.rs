// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Run rules now" by hand: the rules, or one of them, on the mails of a folder that
//! are in the cache. Same actions as for new mail, the newest mails only. Rules of the
//! server run here too then (like "Run rules now" of outlook), the simple ones only.

use lang::{tr, trn};
use gpui::Context;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use mail::mailbox::Rule;
use outlook_core::MessageSummary;

use crate::local_rules::Run;
use crate::state::Shell;

/// mails looked at in one run by hand, the newest first
const RUN_CAP: u32 = store::MAX_LIST;

/// All rules that are on, or only the one asked for.
fn pick_rules(rules: Vec<Rule>, only: Option<&str>) -> Vec<Rule> {
    match only {
        Some(id) => rules.into_iter().filter(|r| r.id == id).collect(),
        None => rules,
    }
}

/// The server rules that can run here: on, and without parts this app does not know
/// (a complex one could hit other mail then on the server). By the order of the server.
fn server_rules_to_run(list: &[Rule]) -> Vec<Rule> {
    let mut out: Vec<Rule> = list.iter().filter(|r| r.enabled && !r.complex).cloned().collect();
    out.sort_by_key(|r| r.sequence);
    out
}

/// A rule that takes mail out of the folder.
fn moves_mail(r: &Rule) -> bool {
    r.delete || r.move_to.as_ref().is_some_and(|f| !f.is_empty())
}

/// What one rule does with the mail it hits, said plain. Delete wins over a move.
fn one_rule_away(r: &Rule, name_of: &dyn Fn(&str) -> String) -> String {
    match r.move_to.as_deref() {
        _ if r.delete => tr!(" It deletes mails.").to_owned(),
        Some(f) if !f.is_empty() => tr!(" It moves mails to {folder}.", folder = name_of(f)),
        _ => String::new(),
    }
}

/// The question before a run: how many rules, where, and if mail goes away.
/// `name_of` gives the name of a folder id, for the one rule that moves.
fn run_question(
    rules: &[Rule],
    one: bool,
    folder: &str,
    name_of: &dyn Fn(&str) -> String,
) -> String {
    let who = match (one, rules.len()) {
        (true, _) => tr!("This rule runs").to_owned(),
        (false, n) => trn!(n, "{n} rule will run", "{n} rules will run"),
    };
    let away = match (one, rules.iter().any(moves_mail)) {
        (_, false) => String::new(),
        (true, true) => rules
            .first()
            .map(|r| one_rule_away(r, name_of))
            .unwrap_or_default(),
        (false, true) => tr!(" Some of them delete or move mails.").to_owned(),
    };
    // a run by hand never forwards, that stays for the server and new mail
    let forward = if rules.iter().any(|r| !r.forward_to.is_empty()) {
        tr!(" Mails are not forwarded.")
    } else {
        ""
    };
    tr!(
        "{who} on the newest {max} mails of {folder} that are on this computer, also on mail they ran on before.{away}{forward}", who = who, max = RUN_CAP, folder = folder, away = away, forward = forward)
}

impl Shell {
    /// The rules of this account that a run by hand uses: the local ones, or the ones
    /// of the server as the rules page loaded them (empty when not loaded yet)
    fn rules_to_run(&self, account: &str) -> Vec<Rule> {
        if self.is_local_account(account) {
            return self.local_rules_of(account);
        }
        self.forms
            .rules
            .as_ref()
            .filter(|f| f.account == account && f.loaded)
            .map(|f| server_rules_to_run(&f.list))
            .unwrap_or_default()
    }

    /// The rules page: "Run on folder" with the folders of the open account.
    pub(crate) fn run_on_folder_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement + use<> {
        let folders: Vec<(String, String)> = self
            .folders
            .iter()
            .map(|f| (f.id.clone(), f.name.clone()))
            .collect();
        let this = cx.entity().downgrade();
        Button::new("rule-run-folder")
            .label(tr!("Run on folder"))
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                folders
                    .iter()
                    .fold(crate::ui::long_menu(menu), |menu, (id, name)| {
                        let (t, id) = (this.clone(), id.clone());
                        menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                            let id = id.clone();
                            let _ = t.update(cx, |s, cx| {
                                s.ask_run_rules_in(Some(id), None, cx);
                                cx.notify();
                            });
                        }))
                    })
            })
    }

    /// Ask first, it can move and delete a lot of mail. `folder` None is the Inbox,
    /// `only` one rule id.
    pub(crate) fn ask_run_rules_in(
        &mut self,
        folder: Option<String>,
        only: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // the account of now, the dialog can stay open over a switch of account
        let account = self.active_id.clone();
        let inbox = self.inbox_of(&account);
        let Some(folder) = folder.or_else(|| inbox.clone()) else {
            self.notice = Some(tr!("This account has no Inbox in the cache").into());
            return;
        };
        let rules = pick_rules(self.rules_to_run(&account), only.as_deref());
        if rules.is_empty() {
            self.notice = Some(if only.is_some() {
                tr!("That rule is off, turn it on first").into()
            } else {
                tr!("No rules that are on").into()
            });
            return;
        }
        // only all rules on the Inbox count as done for the auto pass, and that pass
        // is for imap and pop only
        let mark = only.is_none()
            && inbox.as_deref() == Some(folder.as_str())
            && self.is_local_account(&account);
        let name = self
            .folders
            .iter()
            .find(|f| f.id == folder)
            .map_or_else(|| tr!("the folder").to_owned(), |f| f.name.clone());
        let title = if only.is_some() {
            tr!("Run this rule now?")
        } else {
            tr!("Run the rules now?")
        };
        let danger = rules.iter().any(moves_mail);
        let folder_names: Vec<(String, String)> = self
            .folders
            .iter()
            .map(|f| (f.id.clone(), f.name.clone()))
            .collect();
        self.ask(
            title,
            run_question(&rules, only.is_some(), &name, &|id: &str| {
                folder_names
                    .iter()
                    .find(|(f, _)| f == id)
                    .map_or_else(|| tr!("another folder").to_owned(), |(_, n)| n.clone())
            }),
            tr!("Run"),
            danger,
            move |s, cx| s.run_rules_in(account, folder, only, mark, cx),
            cx,
        );
    }

    /// The cached mails of the folder are read off the UI thread, then the normal
    /// pass runs on them. The account counts as busy from the start. `account` is the
    /// one of the question, the folder id is of that account.
    pub(crate) fn run_rules_in(
        &mut self,
        account: String,
        folder: String,
        only: Option<String>,
        mark: bool,
        cx: &mut Context<Self>,
    ) {
        if account != self.active_id {
            self.notice = Some(tr!("An other account is open now, the rules did not run").into());
            return;
        }
        if self.rules_busy.contains(&account) {
            self.notice = Some(tr!("The rules run already, try again in a moment").into());
            return;
        }
        let rules = pick_rules(self.rules_to_run(&account), only.as_deref());
        if rules.is_empty() {
            self.notice = Some(if only.is_some() {
                tr!("That rule is off, turn it on first").into()
            } else {
                tr!("No rules that are on").into()
            });
            return;
        }
        let Some(store) = self.store_for(&account) else {
            return;
        };
        self.rules_busy.insert(account.clone());
        let job = self
            .rt
            .spawn_blocking(move || -> anyhow::Result<Vec<MessageSummary>> {
                let s = store
                    .lock()
                    .map_err(|_| anyhow::anyhow!("the cache is locked up"))?;
                s.messages(&folder, RUN_CAP).map_err(anyhow::Error::from)
            });
        cx.spawn(async move |this, cx| {
            let list = job.await;
            let _ = this.update(cx, |s, cx| {
                s.rules_busy.remove(&account);
                match list {
                    Ok(Ok(list)) if list.is_empty() => {
                        s.notice = Some(tr!("No mail of that folder is in the cache").into());
                    }
                    Ok(Ok(list)) => {
                        let capped = list.len() >= RUN_CAP as usize;
                        s.run_rules_on(account, list, rules, Run::ByHand { capped, mark }, cx);
                    }
                    Ok(Err(e)) => {
                        tracing::warn!("run rules: no mails read: {e:#}");
                        s.notice = Some(tr!("The mails of that folder could not be read").into());
                    }
                    Err(e) => {
                        tracing::warn!("run rules: {e}");
                        s.notice = Some(tr!("The mails of that folder could not be read").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_simple_server_rules_that_are_on_run_here() {
        let r = |id: &str, seq: u32, enabled: bool, complex: bool| Rule {
            id: id.into(),
            sequence: seq,
            enabled,
            complex,
            ..Rule::default()
        };
        let list = vec![r("b", 2, true, false), r("off", 1, false, false), r("c", 3, true, true), r("a", 1, true, false)];
        let ids: Vec<String> = server_rules_to_run(&list).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn one_rule_or_all() {
        let r = |id: &str| Rule {
            id: id.into(),
            ..Rule::default()
        };
        let all = vec![r("a"), r("b")];
        assert_eq!(pick_rules(all.clone(), None).len(), 2);
        let one = pick_rules(all.clone(), Some("b"));
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].id, "b");
        assert!(pick_rules(all, Some("gone")).is_empty());
    }

    #[test]
    fn the_question_says_what_happens() {
        let flag = Rule {
            id: "f".into(),
            flag: true,
            ..Rule::default()
        };
        let del = Rule {
            id: "d".into(),
            delete: true,
            ..Rule::default()
        };
        let mv = Rule {
            id: "m".into(),
            move_to: Some("f.X".into()),
            ..Rule::default()
        };
        let same = |id: &str| id.to_owned();
        let q = run_question(&[flag.clone(), del.clone()], false, "Inbox", &same);
        assert!(
            q.starts_with("2 rules will run on the newest 5000 mails of Inbox"),
            "{q}"
        );
        assert!(q.ends_with("Some of them delete or move mails."), "{q}");
        let q = run_question(std::slice::from_ref(&flag), false, "Inbox", &same);
        assert!(
            q.starts_with("1 rule will run") && q.ends_with("before."),
            "{q}"
        );
        let q = run_question(std::slice::from_ref(&mv), true, "News", &same);
        assert!(q.starts_with("This rule runs") && q.ends_with("It moves mails to f.X."), "{q}");
        let q = run_question(std::slice::from_ref(&del), true, "News", &same);
        assert!(q.ends_with("It deletes mails."), "{q}");
        assert!(!moves_mail(&Rule {
            move_to: Some(String::new()),
            ..Rule::default()
        }));
    }
}
