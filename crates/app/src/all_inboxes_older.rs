// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only
//! "Load older mail" in All inboxes. That view has no folder on a server, its id
//! "::all-inboxes" went as it was to the server and gave "400 Id is malformed".
//! Now every account in the view gets the page before its own oldest inbox mail.

use lang::tr;
use gpui::Context;

use crate::accounts::ALL_INBOXES;
use crate::state::Shell;

/// how many older mails per account, the same page as one folder gets
const PER_ACCOUNT: u32 = 100;

/// account id, its session, its cache and the folder to ask
pub(crate) type Target =
    (String, session::SessionHandle, std::sync::Arc<std::sync::Mutex<store::Store>>, String);

impl Shell {
    /// the accounts the combined list shows, with what is needed to ask the server
    pub(crate) fn older_targets(&self) -> Vec<Target> {
        let mut ids = vec![self.active_id.clone()];
        ids.extend(self.others.iter().map(|o| o.id.clone()));
        ids.into_iter()
            .filter(|id| self.in_combined(id))
            .filter_map(|id| {
                let h = self.handle_for(&id)?;
                let store = self.store_for(&id)?;
                let inbox = self.inbox_of(&id)?;
                Some((id, h, store, inbox))
            })
            .collect()
    }

    pub(crate) fn fetch_older_all(&mut self, cx: &mut Context<Self>) {
        if self.fetching_older_all {
            return;
        }
        let targets = self.older_targets();
        if targets.is_empty() {
            return;
        }
        self.fetching_older_all = true;
        let task = self.rt.spawn(async move {
            let mut got = 0usize;
            let mut failed: Option<String> = None;
            // one account after the other, not all at once: less load on a slow link
            for (id, h, store, inbox) in targets {
                let oldest = store.lock().ok().and_then(|s| s.oldest(&inbox).ok()).unwrap_or(0);
                match mail::fetch_older(&h, &store, &inbox, oldest, PER_ACCOUNT).await {
                    Ok(n) => got += n,
                    Err(e) => {
                        tracing::warn!("older mail of {id} not loaded: {e:#}");
                        failed.get_or_insert(format!("{e:#}"));
                    }
                }
            }
            (got, failed)
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.fetching_older_all = false;
                match out {
                    Ok((0, None)) => {
                        shell.no_older.insert(ALL_INBOXES.to_owned());
                    }
                    Ok((n, failed)) => {
                        if n > 0 {
                            shell.list_limit = (shell.list_limit + n as u32).min(store::MAX_LIST);
                            shell.reload_from_store();
                        }
                        if let Some(e) = failed {
                            shell.notice = Some(tr!("Older mail not loaded for every account: {e}", e = e));
                        }
                    }
                    Err(e) => shell.notice = Some(tr!("Older mail not loaded: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
