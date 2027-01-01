// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Block a sender, like Outlook: a rule sends their mail to Junk from now on, and their
//! mails in the open folder go there at once. It is a normal rule, so it shows on the
//! Rules page and goes off or away there. On the server for Microsoft 365, in
//! Kopermail for imap, pop3 and Gmail.

use lang::tr;
use gpui::Context;
use mail::MoveTarget;
use mail::folders::{BulkAction, Pick};
use mail::mailbox::Rule;

use crate::state::Shell;

/// The name of a block rule, so it is easy to find back on the Rules page.
pub(crate) fn block_rule_name(address: &str) -> String {
    tr!("Blocked: {address}", address = address)
}

/// The rule of a block: everything from `address` to the Junk folder `junk`, and no
/// other rule after it.
pub(crate) fn block_rule(address: &str, junk: &str) -> Rule {
    Rule {
        name: block_rule_name(address),
        enabled: true,
        // first in line, a other rule must not move it to a folder before
        sequence: 1,
        from: vec![address.to_owned()],
        move_to: Some(junk.to_owned()),
        stop: true,
        ..Rule::default()
    }
}

/// The bare address of a sender: the address field, else the part in < > of From.
fn sender_address(from: &str, address: &str) -> Option<String> {
    let a = address.trim();
    let a = if a.is_empty() {
        mail::bare_address(from).unwrap_or_default().trim()
    } else {
        a
    };
    (a.contains('@') && !a.contains(char::is_whitespace)).then(|| a.to_ascii_lowercase())
}

impl Shell {
    /// "Block sender" on the open or picked mail: ask, then the rule and the sweep.
    pub(crate) fn block_sender(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.selected().cloned() else {
            self.notice = Some(tr!("Open a mail of the sender first").into());
            return;
        };
        let Some(address) = sender_address(&m.from, &m.from_address) else {
            self.notice = Some(tr!("This mail has no sender address to block").into());
            return;
        };
        let own = self.own_addresses(&self.active_id);
        if own.iter().any(|a| a.eq_ignore_ascii_case(&address)) {
            self.notice = Some(tr!("That is your own address, it can not be blocked").into());
            return;
        }
        let Some(junk) = self.junk_folder_id() else {
            self.notice = Some(tr!("This account has no Junk folder to send blocked mail to").into());
            return;
        };
        let folder = m.folder_id.clone();
        let text = tr!(
            "New mail from {address} goes to Junk from now on, and their mails in this folder \
             go there now. To undo it, delete the rule \"{rule}\" in Settings > Rules.", address = address, rule = block_rule_name(&address));
        self.ask(
            tr!("Block {address}?", address = address),
            text,
            tr!("Block"),
            true,
            move |s, cx| s.save_block_rule(address, junk, folder, cx),
            cx,
        );
    }

    /// The mails of the sender in `folder` to Junk, only after the rule is there.
    fn sweep_blocked(
        &mut self,
        address: String,
        junk: &str,
        folder: String,
        cx: &mut Context<Self>,
    ) {
        if folder.is_empty() || folder == junk {
            return;
        }
        self.run_bulk(
            tr!("Block"),
            folder,
            Pick::From(address),
            BulkAction::Move(MoveTarget::Junk),
            cx,
        );
    }

    /// The Junk folder of the open account (rank 4 of the well known folders).
    fn junk_folder_id(&self) -> Option<String> {
        self.folder_ranks
            .iter()
            .find(|(_, rank)| **rank == 4)
            .map(|(id, _)| id.clone())
    }

    fn save_block_rule(
        &mut self,
        address: String,
        junk: String,
        folder: String,
        cx: &mut Context<Self>,
    ) {
        let rule = block_rule(&address, &junk);
        if self.is_local_account(&self.active_id) {
            if self.save_local_block(rule, cx) {
                self.sweep_blocked(address, &junk, folder, cx);
            }
            return;
        }
        if let Err(err) = mail::mailbox::check_rule(&rule) {
            self.notice = Some(format!("{err:#}"));
            return;
        }
        if self.demo {
            self.notice = Some(tr!("Demo mode: the block rule is not saved on a server").into());
            return;
        }
        self.server(
            tr!("Blocking the sender"),
            move |h| async move {
                let list = mail::mailbox::rules(&h).await?;
                if list
                    .iter()
                    .any(|r| is_block_of(&r.from, r.move_to.as_deref(), &rule))
                {
                    return Ok(false);
                }
                // before all other rules, so no other rule moves it first
                let first = list.iter().map(|r| r.sequence).min().unwrap_or(2);
                let rule = Rule {
                    sequence: first.saturating_sub(1).max(1),
                    ..rule
                };
                mail::mailbox::save_rule(&h, &rule).await?;
                Ok(true)
            },
            move |shell, new: bool, cx| {
                shell.sweep_blocked(address, &junk, folder, cx);
                // the sweep sets its own notice, this one tells about the rule
                shell.notice = Some(block_notice(new));
                // the Rules page was open: show the new rule there too
                if shell.forms.rules.is_some() {
                    shell.reload_rules(cx);
                }
            },
            cx,
        );
    }

    /// The block as first local rule. False when it could not be saved, the notice says why.
    fn save_local_block(&mut self, rule: Rule, cx: &mut Context<Self>) -> bool {
        if let Err(why) = crate::local_rules::check_local(&rule) {
            self.notice = Some(why);
            return false;
        }
        let rules = self.settings.local_mail.rules_of(&self.active_id);
        if rules
            .iter()
            .any(|r| is_block_of(&r.from, r.move_to.as_deref(), &rule))
        {
            self.notice = Some(block_notice(false));
            return true;
        }
        if rules.len() >= settings::MAX_LOCAL_RULES {
            self.notice =
                Some(tr!("That is the most rules one account can have, delete one first").into());
            return false;
        }
        let mut kept = crate::local_rules::from_rule(&rule);
        kept.id = format!("r{:x}", chrono::Utc::now().timestamp_micros());
        let account = self.active_id.clone();
        // at the top: the rules run in list order, a other rule with stop must not win
        self.update_settings(
            move |st| {
                st.local_mail
                    .rules
                    .entry(account)
                    .or_default()
                    .insert(0, kept)
            },
            cx,
        );
        // only when the Rules page of this account is open, else it would ask a server
        if self
            .forms
            .rules
            .as_ref()
            .is_some_and(|f| f.local && f.account == self.active_id)
        {
            self.reload_rules(cx);
        }
        self.notice = Some(block_notice(true));
        true
    }
}

/// Already a rule that sends this one sender to the same Junk folder?
fn is_block_of(from: &[String], move_to: Option<&str>, rule: &Rule) -> bool {
    from.len() == 1
        && rule
            .from
            .first()
            .is_some_and(|a| a.eq_ignore_ascii_case(&from[0]))
        && move_to == rule.move_to.as_deref()
}

fn block_notice(new: bool) -> String {
    if new {
        tr!("Sender blocked, new mail of them goes to Junk").into()
    } else {
        tr!("This sender was already blocked, their mails go to Junk").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_rule_moves_all_of_one_sender_to_junk() {
        let r = block_rule("spam@example.com", "junk-id");
        assert_eq!(r.name, "Blocked: spam@example.com");
        assert_eq!(r.from, vec!["spam@example.com".to_owned()]);
        assert_eq!(r.move_to.as_deref(), Some("junk-id"));
        assert!(r.enabled && r.stop && !r.delete);
        assert!(r.subject_contains.is_empty() && r.sent_to.is_empty());
    }

    #[test]
    fn the_address_comes_from_the_field_or_from() {
        assert_eq!(
            sender_address("x", " Ana@Example.com ").as_deref(),
            Some("ana@example.com")
        );
        assert_eq!(
            sender_address("Ana <ana@example.com>", "").as_deref(),
            Some("ana@example.com")
        );
        assert_eq!(sender_address("Ana", ""), None);
        assert_eq!(sender_address("", "not an address"), None);
    }
}
