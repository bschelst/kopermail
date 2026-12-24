// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One round with the pop3 server: take the new mails (by uidl, each one once), then
//! remove from the server what the leave-on-server rules say. The mail is saved here
//! before it gets DELE, and a uidl is only forgotten after QUIT went well.

use std::collections::HashSet;

use anyhow::Result;
use tokio::io::{AsyncRead, AsyncWrite};

use super::client::{Client, MAX_LISTED, MAX_MAIL};
use super::local::{ALREADY_THERE, Known, Local};

/// most mails taken in one round, the rest comes the next round
pub const MAX_PER_ROUND: usize = 100;
/// most bytes taken in one round
pub const MAX_BYTES_ROUND: usize = 100 * 1024 * 1024;
const DAY: i64 = 86_400;

/// What stays on the server after the mail is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leave {
    /// false: the server copy goes right after it is here
    pub keep: bool,
    /// keep: remove after so many days, 0 never
    pub remove_after_days: u32,
    /// keep: remove once the mail is deleted here for good (out of Deleted Items)
    pub remove_when_deleted: bool,
}

impl Default for Leave {
    fn default() -> Self {
        Self {
            keep: true,
            remove_after_days: 0,
            remove_when_deleted: false,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub fetched: usize,
    pub removed: usize,
    /// too big, left on the server
    pub skipped: usize,
    /// more new mails wait for the next round
    pub more: bool,
}

/// Does the server copy of a mail we have go now?
pub fn should_remove(k: &Known, leave: &Leave, now: i64) -> bool {
    // never taken (too big): the user never had it, it stays
    if k.mail.is_none() {
        return false;
    }
    if !leave.keep {
        return true;
    }
    let old = leave.remove_after_days > 0
        && now.saturating_sub(k.fetched) >= i64::from(leave.remove_after_days) * DAY;
    old || (leave.remove_when_deleted && k.gone)
}

pub async fn round<S>(c: &mut Client<S>, local: &mut Local, leave: &Leave, now: i64) -> Result<Report>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut rep = Report::default();
    let (count, _) = c.stat().await?;
    let (uidls, sizes) = if count == 0 {
        (Vec::new(), Default::default())
    } else {
        (c.uidl().await?, c.list().await?)
    };
    let had = local.uidls()?;
    let had: HashSet<&str> = had.iter().map(String::as_str).collect();
    if !local.started()? {
        local.note_old(&uidls, ALREADY_THERE)?;
    } else if !had.is_empty() && !uidls.is_empty() && !uidls.iter().any(|(_, u)| had.contains(u.as_str())) {
        // nothing of the list is known but we had mail. Can be the old mail with new
        // uidls, can be all new: not known, the Date decides
        local.note_old(&uidls, 0)?;
    }
    let mut remove: Vec<(u32, String)> = Vec::new();
    let mut bytes = 0usize;
    for (n, u) in &uidls {
        let k = match local.known(u)? {
            Some(k) => k,
            None => {
                if rep.fetched >= MAX_PER_ROUND || bytes >= MAX_BYTES_ROUND {
                    rep.more = true;
                    continue;
                }
                let size = sizes.get(n).copied().unwrap_or(0);
                if size > MAX_MAIL {
                    tracing::warn!("pop: a mail of {size} bytes is too big, it stays on the server");
                    local.skip_uidl(u, now)?;
                    rep.skipped += 1;
                    continue;
                }
                let raw = match c.retr(*n).await {
                    Ok(raw) => raw,
                    // one mail the server will not give must not stop all mail after it,
                    // every round again. Only on a clean -ERR: after any other error the
                    // connection is out of step and the round stops
                    Err(e) if e.downcast_ref::<super::client::Refused>().is_some() => {
                        tracing::warn!("pop: mail {n} not fetched, the next round tries again: {e:#}");
                        rep.skipped += 1;
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                bytes += raw.len();
                // saved (with its uidl) before anything is removed on the server
                let id = local.add_fetched(u, &raw, now)?;
                rep.fetched += 1;
                Known {
                    fetched: now,
                    mail: Some(id),
                    gone: false,
                }
            }
        };
        if should_remove(&k, leave, now) {
            remove.push((*n, u.clone()));
        }
    }
    for (n, _) in &remove {
        c.dele(*n).await?;
    }
    c.quit().await?;
    rep.removed = remove.len();
    // QUIT went well: what got DELE is gone now, and what is no longer listed too
    let mut forget: Vec<String> = remove.into_iter().map(|(_, u)| u).collect();
    // an empty or short list is not trusted to forget: a server that answers less once
    // would else make every kept mail download again the round after. Only a UIDL list
    // as long as STAT said counts
    if count > 0 && uidls.len() >= count as usize && uidls.len() < MAX_LISTED {
        let listed: HashSet<&str> = uidls.iter().map(|(_, u)| u.as_str()).collect();
        forget.extend(local.uidls()?.into_iter().filter(|u| !listed.contains(u.as_str())));
    }
    local.forget_uidls(&forget)?;
    Ok(rep)
}
