// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Readable drafts of a encrypted mail that must go off the server, when the mail itself
//! is gone here already (sent, discarded, deleted). Their ids wait in the encrypted cache
//! of the account and are tried again till the server has them not anymore.

use lang::{tk, tr};
use std::collections::HashSet;

use gpui::Context;
use outlook_core::clock::unix_now as now;
use store::Store;

use crate::state::Shell;

const KEY: &str = "erase-drafts";
/// more then this never waits in a normal life, the oldest go out of the list first
const MAX_KEPT: usize = 500;

pub(crate) const STILL_THERE: &str =
    tk!("an older readable version is still in Drafts on the mail server, deleting it is tried again");
const NOT_KEPT: &str =
    tk!("An older readable version is still in Drafts on the mail server, delete it there yourself");

/// In the shell: only who has something waiting, the ids are in the cache.
#[derive(Default)]
pub(crate) struct EraseLater {
    /// accounts with ids that wait
    pub(crate) accounts: HashSet<String>,
    /// accounts with a try on the way
    busy: HashSet<String>,
}

fn kept(store: &Store) -> anyhow::Result<Vec<String>> {
    match store.get_kv(KEY)? {
        Some((data, _)) => Ok(serde_json::from_slice(&data)?),
        None => Ok(Vec::new()),
    }
}

fn save(store: &mut Store, ids: &[String]) -> anyhow::Result<()> {
    Ok(store.put_kv(KEY, &serde_json::to_vec(ids)?, now())?)
}

/// These wait too from now on, each one once.
fn keep(store: &mut Store, ids: &[String]) -> anyhow::Result<()> {
    let mut all = kept(store).unwrap_or_else(|e| {
        tracing::warn!("drafts to erase not readable, a new list: {e:#}");
        Vec::new()
    });
    for id in ids {
        if !all.contains(id) {
            all.push(id.clone());
        }
    }
    let from = all.len().saturating_sub(MAX_KEPT);
    save(store, &all[from..])
}

/// `asked` was tried and `left` is still there: the others are done. True when nothing
/// waits anymore.
fn done(store: &mut Store, asked: &[String], left: &[String]) -> anyhow::Result<bool> {
    // read again, an other mail can have added some during the try
    let rest: Vec<String> = kept(store)?
        .into_iter()
        .filter(|id| !asked.contains(id) || left.contains(id))
        .collect();
    save(store, &rest)?;
    Ok(rest.is_empty())
}

impl Shell {
    /// Write the ids in the cache of the account. False: that did not work.
    pub(crate) fn keep_to_erase(&mut self, account: &str, ids: &[String]) -> bool {
        if ids.is_empty() {
            return true;
        }
        let saved = match self.store_for(account) {
            Some(store) => match store.lock() {
                Ok(mut s) => keep(&mut s, ids),
                Err(_) => Err(anyhow::anyhow!("the cache is locked by a crash")),
            },
            None => Err(anyhow::anyhow!("no cache for this account")),
        };
        match saved {
            Ok(()) => {
                self.local.erase.accounts.insert(account.to_owned());
                true
            }
            Err(e) => {
                tracing::warn!("drafts to erase not saved: {e:#}");
                false
            }
        }
    }

    /// The mail is gone here: the readable drafts of before Encrypt went on go too. First
    /// in the cache, then tried now and later again when it does not work.
    pub(crate) fn erase_leaving(&mut self, account: &str, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() || self.demo {
            return;
        }
        if self.keep_to_erase(account, &ids) {
            self.ensure_local_timer(cx);
            if self.ready_handle(account).is_some() {
                self.erase_kept(account, true, cx);
            } else {
                self.notice = Some(tr!("Deleted here, but {still_there}", still_there = lang::text(STILL_THERE)));
            }
            return;
        }
        // not saved: this one try is all there is
        let Some(h) = self.ready_handle(account) else {
            self.notice = Some(lang::text(NOT_KEPT).into());
            return;
        };
        let task = self.rt.spawn(async move { mail::discard_all(&h, ids).await });
        cx.spawn(async move |this, cx| {
            if task.await.is_ok_and(|left| left.is_empty()) {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(lang::text(NOT_KEPT).into());
                cx.notify();
            });
        })
        .detach();
    }

    /// After a send: what did not go off the server waits. Gives what the "Sent" line says
    /// about it, nothing when all is gone.
    pub(crate) fn keep_after_send(&mut self, account: &str, left: &[String], cx: &mut Context<Self>) -> String {
        if left.is_empty() {
            return String::new();
        }
        if self.keep_to_erase(account, left) {
            self.ensure_local_timer(cx);
            tr!(", but {still_there}", still_there = lang::text(STILL_THERE))
        } else {
            format!(". {}", lang::text(NOT_KEPT))
        }
    }

    /// Try what waits for `account`. `say`: the user just did something, a failure is told
    /// then. The timer is silent, else it says the same every 2 minutes.
    pub(crate) fn erase_kept(&mut self, account: &str, say: bool, cx: &mut Context<Self>) {
        if self.demo || !self.local.erase.accounts.contains(account) || self.local.erase.busy.contains(account) {
            return;
        }
        let (Some(h), Some(store)) = (self.ready_handle(account), self.store_for(account)) else {
            return;
        };
        let ids = match store.lock().map(|s| kept(&s)) {
            Ok(Ok(ids)) => ids,
            Ok(Err(e)) => {
                tracing::warn!("drafts to erase not read: {e:#}");
                return;
            }
            Err(_) => return,
        };
        if ids.is_empty() {
            self.local.erase.accounts.remove(account);
            return;
        }
        self.local.erase.busy.insert(account.to_owned());
        let (account, asked) = (account.to_owned(), ids.clone());
        let task = self.rt.spawn(async move { mail::discard_all(&h, ids).await });
        cx.spawn(async move |this, cx| {
            // a crash says nothing about what is gone, all of them again then
            let left = task.await.unwrap_or_else(|_| asked.clone());
            let _ = this.update(cx, |s, cx| {
                s.local.erase.busy.remove(&account);
                match store.lock().map(|mut st| done(&mut st, &asked, &left)) {
                    Ok(Ok(true)) => {
                        s.local.erase.accounts.remove(&account);
                    }
                    Ok(Ok(false)) => {}
                    Ok(Err(e)) => tracing::warn!("drafts to erase not updated: {e:#}"),
                    Err(_) => tracing::warn!("drafts to erase not updated, the cache is locked by a crash"),
                }
                if say && !left.is_empty() {
                    s.notice = Some(tr!("Deleted here, but {still_there}", still_there = lang::text(STILL_THERE)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// At start: is there something left to erase from the last time?
    pub(crate) fn load_to_erase(&mut self, account: &str) {
        let Some(store) = self.store_for(account) else { return };
        match store.lock().map(|s| kept(&s)) {
            Ok(Ok(ids)) if !ids.is_empty() => {
                self.local.erase.accounts.insert(account.to_owned());
            }
            Ok(Err(e)) => tracing::warn!("drafts to erase not read: {e:#}"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn what_did_not_go_waits_for_the_next_try() {
        let mut st = Store::open_in_memory().unwrap();
        assert!(kept(&st).unwrap().is_empty());
        keep(&mut st, &ids(&["a", "b"])).unwrap();
        keep(&mut st, &ids(&["b", "c"])).unwrap();
        assert_eq!(kept(&st).unwrap(), ids(&["a", "b", "c"]));
        // c came in while a and b were tried, b did not go
        assert!(!done(&mut st, &ids(&["a", "b"]), &ids(&["b"])).unwrap());
        assert_eq!(kept(&st).unwrap(), ids(&["b", "c"]));
        assert!(done(&mut st, &ids(&["b", "c"]), &[]).unwrap());
        assert!(kept(&st).unwrap().is_empty());
    }

    #[test]
    fn clearing_the_cache_does_not_forget_them() {
        let mut st = Store::open_in_memory().unwrap();
        keep(&mut st, &ids(&["a"])).unwrap();
        st.clear().unwrap();
        assert_eq!(kept(&st).unwrap(), ids(&["a"]));
    }

    #[test]
    fn a_broken_or_endless_list_does_not_stop_it() {
        let mut st = Store::open_in_memory().unwrap();
        st.put_kv(KEY, b"no json", 1).unwrap();
        assert!(kept(&st).is_err());
        let many: Vec<String> = (0..MAX_KEPT + 3).map(|i| i.to_string()).collect();
        keep(&mut st, &many).unwrap();
        let now = kept(&st).unwrap();
        assert_eq!((now.len(), now[0].as_str()), (MAX_KEPT, "3"));
    }
}
