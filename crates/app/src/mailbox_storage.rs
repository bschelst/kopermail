// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Mailbox on the server, like the Storage page of outlook: what the mailbox
//! of the open account takes on the server against its quota, per folder, with Empty.
//! And the "your mailbox is n% full" bar under the folders, from the same numbers.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::Context;
use outlook_core::Folder;

use crate::state::Shell;

/// from this full the bar under the folders shows, like outlook
pub(crate) const WARN_AT: u8 = 90;
/// a walk over all folders of a big mailbox takes a while through the page
const LOAD_TIMEOUT: Duration = Duration::from_secs(180);
/// the numbers on the page are fresh this long, a new open within it asks nothing
const FRESH: Duration = Duration::from_secs(5 * 60);
/// the bar under the folders: checked a while after the start, then once a day
const FIRST_CHECK: Duration = Duration::from_secs(3 * 60);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// rows in the folder table, the biggest ones
pub(crate) const MAX_ROWS: usize = 25;
/// parts in the bar, the rest is "Other"
pub(crate) const BAR_PARTS: usize = 3;

/// One folder on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderUse {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub count: u32,
}

/// The mailbox on the server: in use, the quota when known, the folders biggest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Usage {
    pub used: u64,
    pub limit: Option<u64>,
    pub folders: Vec<FolderUse>,
}

pub(crate) enum Load {
    Busy,
    Ready(Arc<Usage>),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct MailboxStorage {
    /// the account the page shows, and how far it is
    pub account: String,
    pub load: Option<Load>,
    pub at: Option<Instant>,
    /// (used, limit) per account, for the bar under the folders
    pub quota: HashMap<String, (u64, u64)>,
    /// the daily check runs
    pub checking: bool,
}

/// How full, 0..=100, when the quota is known.
pub(crate) fn percent(used: u64, limit: Option<u64>) -> Option<u8> {
    let limit = limit.filter(|l| *l > 0)?;
    let p = (used as f64 / limit as f64 * 100.).round().clamp(0., 100.);
    Some(p as u8)
}

/// The percent for the bar under the folders, only when it is that full.
pub(crate) fn full_warning(used: u64, limit: u64) -> Option<u8> {
    percent(used, Some(limit)).filter(|p| *p >= WARN_AT)
}

/// The sizes of the server joined with the names and counts of the folder list,
/// biggest first. A folder the list does not know (a hidden one of the system) counts
/// in the total, not in the table.
pub(crate) fn join(sizes: &[(String, u64)], folders: &[Folder]) -> Vec<FolderUse> {
    let mut out: Vec<FolderUse> = sizes
        .iter()
        .filter_map(|(id, bytes)| {
            let f = folders.iter().find(|f| &f.id == id)?;
            Some(FolderUse {
                id: id.clone(),
                name: f.name.clone(),
                bytes: *bytes,
                count: f.total,
            })
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    out
}

/// The parts of the bar: the biggest folders, and the rest as "Other" (None name).
pub(crate) fn bar_parts(u: &Usage) -> Vec<(Option<String>, u64)> {
    let mut parts: Vec<(Option<String>, u64)> = u
        .folders
        .iter()
        .filter(|f| f.bytes > 0)
        .take(BAR_PARTS)
        .map(|f| (Some(f.name.clone()), f.bytes))
        .collect();
    let named: u64 = parts.iter().map(|(_, b)| *b).sum();
    let rest = u.used.saturating_sub(named);
    if rest > 0 {
        parts.push((None, rest));
    }
    parts
}

impl Shell {
    /// The page opens: the numbers of the open account, unless they are fresh.
    pub(crate) fn open_mailbox_storage(&mut self, cx: &mut Context<Self>) {
        let account = self.active_id.clone();
        if self.demo {
            let u = demo_usage(&self.folders);
            self.mailbox_storage.quota.insert(account.clone(), (u.used, u.limit.unwrap_or(0)));
            self.mailbox_storage.account = account;
            self.mailbox_storage.load = Some(Load::Ready(Arc::new(u)));
            return;
        }
        let fresh = self.mailbox_storage.account == account
            && self.mailbox_storage.at.is_some_and(|t| t.elapsed() < FRESH)
            && matches!(self.mailbox_storage.load, Some(Load::Ready(_)));
        if fresh || matches!(self.mailbox_storage.load, Some(Load::Busy)) && self.mailbox_storage.account == account {
            return;
        }
        self.load_mailbox_storage(account, cx);
    }

    /// Ask the server again, also when fresh (after an Empty, the Refresh button).
    pub(crate) fn load_mailbox_storage(&mut self, account: String, cx: &mut Context<Self>) {
        let Some(h) = self.handle_for(&account) else {
            self.mailbox_storage.account = account;
            self.mailbox_storage.load =
                Some(Load::Failed("The account is not connected yet.".into()));
            cx.notify();
            return;
        };
        let imap = self.kind_of(&account).is_mail_server();
        let folders = self.folders_for_storage(&account);
        self.mailbox_storage.account = account.clone();
        self.mailbox_storage.load = Some(Load::Busy);
        cx.notify();
        let job = self.rt.spawn(async move {
            tokio::time::timeout(LOAD_TIMEOUT, ask_usage(&h, imap, &folders)).await
        });
        cx.spawn(async move |this, cx| {
            let got = job.await;
            let _ = this.update(cx, |s, cx| {
                if s.mailbox_storage.account != account {
                    return;
                }
                let load = match got {
                    Ok(Ok(Ok(u))) => {
                        if let Some(l) = u.limit {
                            s.mailbox_storage.quota.insert(account.clone(), (u.used, l));
                        }
                        s.mailbox_storage.at = Some(Instant::now());
                        Load::Ready(Arc::new(u))
                    }
                    Ok(Ok(Err(e))) => {
                        tracing::warn!("mailbox storage of {account}: {e:#}");
                        Load::Failed(format!("The server did not give the sizes: {e:#}"))
                    }
                    Ok(Err(_)) => Load::Failed("The server did not answer in time.".into()),
                    Err(e) => Load::Failed(format!("Counting stopped: {e}")),
                };
                s.mailbox_storage.load = Some(load);
                cx.notify();
            });
        })
        .detach();
    }

    fn folders_for_storage(&self, account: &str) -> Vec<Folder> {
        if account == self.active_id {
            return self.folders.clone();
        }
        self.others
            .iter()
            .find(|o| o.id == account)
            .map(|o| o.folders.clone())
            .unwrap_or_default()
    }

    /// The bar under the folders of the open account, when it is that full.
    pub(crate) fn mailbox_full_percent(&self) -> Option<u8> {
        let (used, limit) = self.mailbox_storage.quota.get(&self.active_id)?;
        full_warning(*used, *limit)
    }

    /// At the start: a while later the quota of every account, then once a day. Only
    /// the numbers for the bar, quietly; nothing shows when the server gives no quota.
    pub(crate) fn start_quota_checks(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            // the bar under the folders shows in demo mode, for the screen checks
            let u = demo_usage(&self.folders);
            self.mailbox_storage.quota.insert(self.active_id.clone(), (u.used, u.limit.unwrap_or(0)));
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut wait = FIRST_CHECK;
            loop {
                cx.background_executor().timer(wait).await;
                wait = CHECK_EVERY;
                if this.update(cx, |s, cx| s.check_quotas(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn check_quotas(&mut self, cx: &mut Context<Self>) {
        if self.demo || self.mailbox_storage.checking {
            return;
        }
        let ids: Vec<String> = std::iter::once(self.active_id.clone())
            .chain(self.others.iter().map(|o| o.id.clone()))
            .collect();
        let jobs: Vec<(String, session::SessionHandle, bool, Vec<Folder>)> = ids
            .into_iter()
            .filter_map(|id| {
                let h = self.handle_for(&id)?;
                let imap = self.kind_of(&id).is_mail_server();
                let folders = self.folders_for_storage(&id);
                Some((id, h, imap, folders))
            })
            .collect();
        self.mailbox_storage.checking = true;
        let job = self.rt.spawn(async move {
            let mut out = Vec::new();
            for (id, h, imap, folders) in jobs {
                match tokio::time::timeout(LOAD_TIMEOUT, ask_usage(&h, imap, &folders)).await {
                    Ok(Ok(u)) => out.push((id, u.used, u.limit)),
                    Ok(Err(e)) => tracing::info!("quota check of {id}: {e:#}"),
                    Err(_) => tracing::info!("quota check of {id}: no answer in time"),
                }
            }
            out
        });
        cx.spawn(async move |this, cx| {
            let found = job.await.unwrap_or_default();
            let _ = this.update(cx, |s, cx| {
                s.mailbox_storage.checking = false;
                for (id, used, limit) in found {
                    if let Some(l) = limit {
                        s.mailbox_storage.quota.insert(id, (used, l));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Demo mode: a mailbox of 1.98 GB that is 92% full, over the demo folders.
fn demo_usage(folders: &[Folder]) -> Usage {
    const MB: u64 = 1024 * 1024;
    let limit = 2028 * MB;
    let shares = [1065 * MB, 424 * MB, 180 * MB, 92 * MB, 40 * MB, 12 * MB];
    let sizes: Vec<(String, u64)> = folders
        .iter()
        .zip(shares.iter().chain(std::iter::repeat(&(MB / 2))))
        .map(|(f, b)| (f.id.clone(), *b))
        .collect();
    let used = (limit as f64 * 0.92) as u64;
    // the demo folders have no totals, made-up ones so the counts and Empty show
    let counts = [8412u32, 37, 2160, 954, 312, 88];
    let mut rows = join(&sizes, folders);
    for (i, r) in rows.iter_mut().enumerate() {
        if r.count == 0 {
            r.count = counts.get(i).copied().unwrap_or(14);
        }
    }
    Usage { used, limit: Some(limit), folders: rows }
}

/// The numbers from the server. IMAP: the QUOTA of the server, no sizes per folder.
async fn ask_usage(
    h: &session::SessionHandle,
    imap: bool,
    folders: &[Folder],
) -> anyhow::Result<Usage> {
    if imap {
        let size = mail::mailbox_size(h, true).await?;
        let size = size.ok_or_else(|| anyhow::anyhow!("this server tells no mailbox size"))?;
        return Ok(Usage { used: size.used, limit: size.limit, folders: Vec::new() });
    }
    let sizes = mail::folder_sizes(h)
        .await?
        .ok_or_else(|| anyhow::anyhow!("the server gives no folder sizes"))?;
    let used = sizes.iter().fold(0u64, |a, (_, b)| a.saturating_add(*b));
    let limit = mail::microsoft_quota(h).await;
    Ok(Usage { used, limit, folders: join(&sizes, folders) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, total: u32) -> Folder {
        Folder { id: id.into(), name: name.into(), unread: 0, parent_id: None, total }
    }

    #[test]
    fn percent_only_with_a_quota() {
        assert_eq!(percent(1_450, Some(1_980)), Some(73));
        assert_eq!(percent(5, None), None);
        assert_eq!(percent(5, Some(0)), None);
        // over the quota stays 100
        assert_eq!(percent(300, Some(200)), Some(100));
    }

    #[test]
    fn the_bar_under_the_folders_only_when_nearly_full() {
        assert_eq!(full_warning(92, 100), Some(92));
        assert_eq!(full_warning(90, 100), Some(90));
        assert_eq!(full_warning(89, 100), None);
    }

    #[test]
    fn sizes_get_names_and_counts_biggest_first() {
        let folders = [folder("i", "Inbox", 2591), folder("d", "Deleted Items", 6026)];
        let sizes = [("i".into(), 424), ("d".into(), 1040), ("x".into(), 9)];
        let got = join(&sizes, &folders);
        assert_eq!(got.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Deleted Items", "Inbox"]);
        assert_eq!(got[0].count, 6026);
    }

    #[test]
    fn the_bar_has_the_biggest_and_the_rest_as_other() {
        let f = |n: &str, b: u64| FolderUse { id: n.into(), name: n.into(), bytes: b, count: 1 };
        let u = Usage {
            used: 1000,
            limit: None,
            folders: vec![f("a", 500), f("b", 300), f("c", 100), f("d", 50)],
        };
        let parts = bar_parts(&u);
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[3], (None, 100));
        // everything in the named parts: no Other
        let all = Usage { used: 500, limit: None, folders: vec![f("a", 500)] };
        assert_eq!(bar_parts(&all), vec![(Some("a".into()), 500)]);
    }
}
