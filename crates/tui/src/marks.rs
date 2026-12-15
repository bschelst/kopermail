// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Undo of the last delete or move (z), conversations together (t) and blocking a
//! sender (B): a rule to Junk, the same rule the window app makes.

use std::collections::HashMap;

use mail::MoveTarget;
use mail::mailbox::Rule;
use outlook_core::MessageSummary;

use crate::accounts::Feature;
use crate::app::App;
use crate::jobs::{Out, Reload, shown};
use crate::text;

impl App {
    /// The server moved a mail: its new id can go back with z.
    pub fn moved(&mut self, what: &'static str, old_id: &str, result: Result<Option<String>, String>) {
        let from = self.undo_wait.remove(old_id);
        match result {
            Ok(new_id) => {
                if let (Some(new_id), Some(folder)) = (new_id, from) {
                    self.undo.push((new_id, folder));
                }
                self.status = if self.undo.is_empty() {
                    what.to_owned()
                } else {
                    format!("{what}, z puts it back")
                };
            }
            Err(e) => {
                self.sync();
                self.status = format!("not {what}: {}", text::one_line(&e));
            }
        }
    }

    /// z: the mails of the last delete or move go back to where they were.
    pub fn undo_last(&mut self) {
        if self.undo.is_empty() {
            self.status = if self.demo {
                "demo: undo needs a server".into()
            } else if self.undo_wait.is_empty() {
                "nothing to undo".into()
            } else {
                "the server is still busy, z again in a moment".into()
            };
            return;
        }
        let back = std::mem::take(&mut self.undo);
        let n = back.len();
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let mut failed = None;
            for (id, folder) in &back {
                if let Err(e) = mail::move_to(&api, id, &MoveTarget::Folder(folder.clone())).await {
                    failed = Some(e);
                }
            }
            let what = if n == 1 { "put back".to_owned() } else { format!("{n} mails put back") };
            let result = failed.map_or(Ok(()), |e| shown::<()>(Err(e)));
            Out::Done { what, result, reload: Reload::Sync }
        });
        self.status = "putting it back…".into();
    }

    /// t: the mails of one conversation together, or by date again.
    pub fn toggle_threads(&mut self) {
        self.threads = !self.threads;
        self.reload_messages();
        self.status = if self.threads { "conversations together" } else { "by date" }.into();
    }

    /// B: a rule sends all mail of this sender to Junk, and this mail goes there now.
    pub fn block_sender(&mut self) {
        if !self.allowed(Feature::BlockSender) {
            return;
        }
        let Some(m) = self.current_mail() else {
            self.status = "select a mail first".into();
            return;
        };
        let address = if m.from_address.trim().is_empty() {
            mail::bare_address(&m.from).unwrap_or_default().to_owned()
        } else {
            m.from_address.trim().to_owned()
        };
        if mail::bare_address(&address).is_none() {
            self.status = "this sender has no address to block".into();
            return;
        }
        let Some(junk) = self.junk_folder() else {
            self.status = "no Junk Email folder in this account".into();
            return;
        };
        let rule = Rule {
            name: format!("Blocked: {address}"),
            enabled: true,
            sequence: 1,
            from: vec![address.clone()],
            move_to: Some(junk),
            stop: true,
            ..Rule::default()
        };
        if let Err(e) = mail::mailbox::check_rule(&rule) {
            self.status = format!("{e:#}");
            return;
        }
        let this = vec![m];
        self.gone(this, &crate::engine::Op::Move(MoveTarget::Junk));
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = async {
                let list = mail::mailbox::rules(&api).await?;
                let known = list.iter().any(|r| {
                    r.from.len() == 1
                        && r.from[0].eq_ignore_ascii_case(&address)
                        && r.move_to == rule.move_to
                });
                if !known {
                    let first = list.iter().map(|r| r.sequence).min().unwrap_or(2);
                    let rule = Rule { sequence: first.saturating_sub(1).max(1), ..rule };
                    mail::mailbox::save_rule(&api, &rule).await?;
                }
                anyhow::Ok(())
            }
            .await;
            Out::Done { what: "sender blocked, their mail goes to Junk".into(), result: shown(result), reload: Reload::Nothing }
        });
    }

    fn junk_folder(&self) -> Option<String> {
        self.folders
            .iter()
            .find(|(f, _)| {
                let n = f.name.to_lowercase();
                f.id.eq_ignore_ascii_case("junkemail")
                    || ["junk email", "junk", "ongewenste e-mail", "spam"].contains(&n.as_str())
            })
            .map(|(f, _)| f.id.clone())
    }
}

/// Mails of one conversation after each other, the conversation where its newest mail
/// is; inside it newest first. Mails without a conversation stay alone.
pub fn by_thread(list: Vec<MessageSummary>) -> Vec<MessageSummary> {
    let mut groups: Vec<Vec<MessageSummary>> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for m in list {
        let key = m.conversation_id.clone();
        match at.get(&key).filter(|_| !key.is_empty()) {
            Some(&i) => groups[i].push(m),
            None => {
                at.insert(key, groups.len());
                groups.push(vec![m]);
            }
        }
    }
    groups.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(id: &str, conv: &str) -> MessageSummary {
        MessageSummary { id: id.into(), conversation_id: conv.into(), ..MessageSummary::default() }
    }

    #[test]
    fn a_conversation_stays_together_where_its_newest_is() {
        let list = vec![mail("1", "a"), mail("2", "b"), mail("3", "a"), mail("4", ""), mail("5", "")];
        let ids: Vec<String> = by_thread(list).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["1", "3", "2", "4", "5"]);
    }
}
