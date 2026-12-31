// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The waiting mails on disk, so a crash or a quit loses nothing.

use super::*;

#[derive(Serialize)]
struct StoredRef<'a> {
    v: u8,
    kind: &'a ComposeKind,
    draft: &'a Draft,
    dref: Option<&'a DraftRef>,
    tries: u32,
    check: bool,
    refused: Option<&'a str>,
    merge: bool,
}

/// A row read back, v:1 rows get the defaults for what they did not have.
#[derive(Deserialize)]
pub(crate) struct Stored {
    pub(super) v: u8,
    pub kind: ComposeKind,
    pub draft: Draft,
    pub dref: Option<DraftRef>,
    #[serde(default)]
    pub tries: u32,
    #[serde(default)]
    pub check: bool,
    #[serde(default)]
    pub refused: Option<String>,
    #[serde(default)]
    pub merge: bool,
}

pub(crate) fn encode(q: &Queued) -> anyhow::Result<Vec<u8>> {
    Ok(serde_json::to_vec(&StoredRef {
        v: ROW_VERSION,
        kind: &q.kind,
        draft: &q.draft,
        dref: q.dref.as_ref(),
        tries: q.tries,
        check: q.check,
        refused: q.refused.as_deref(),
        merge: q.merge,
    })?)
}

pub(crate) fn decode(data: &[u8]) -> anyhow::Result<Stored> {
    let s: Stored = serde_json::from_slice(data)?;
    if !(1..=ROW_VERSION).contains(&s.v) {
        anyhow::bail!("outbox row of an unknown version {}", s.v);
    }
    Ok(s)
}

/// The same row, now one that waits for the user. The mark of the try stays with it, so a
/// new Send looks for that one first.
pub(super) fn refused_row(data: &[u8], why: &str) -> anyhow::Result<Vec<u8>> {
    let s = decode(data)?;
    let mut q = Queued {
        account: String::new(),
        kind: s.kind,
        draft: s.draft,
        dref: s.dref,
        row: None,
        tries: s.tries,
        check: true,
        refused: Some(why.to_owned()),
        merge: s.merge,
    };
    q.keep_mark();
    q.check = false;
    encode(&q)
}

/// A new mark for a mail that has none yet (or a odd one from a old row).
pub(super) fn ensure_mark(draft: &mut Draft) {
    if !draft.outbox_id.as_deref().is_some_and(mail::valid_mark) {
        draft.outbox_id = Some(uuid::Uuid::new_v4().simple().to_string());
    }
}

impl Shell {
    pub(super) fn keep_on_quit(&mut self, q: &mut Queued) {
        // save_row: the row is often there already (made at queue time), the check
        // flag must reach it too
        if let Err(e) = self.save_row(q) {
            tracing::warn!("outbox: the waiting mail could not be saved, it is lost: {e:#}");
        }
    }

    /// Mails that are only in memory (saving failed before) get one more go on quit.
    pub(super) fn save_unsaved_outbox(&mut self) {
        let mut list = std::mem::take(&mut self.outbox);
        for q in list.iter_mut().filter(|q| q.row.is_none()) {
            if let Err(e) = self.persist(q) {
                tracing::warn!("outbox: a waiting mail could not be saved, it is lost: {e:#}");
            }
        }
        self.outbox = list;
    }

    /// The cache of an account, open or in the background.
    pub(crate) fn store_for(&self, id: &str) -> Option<Arc<Mutex<store::Store>>> {
        if id == self.active_id {
            return Some(self.store.clone());
        }
        self.others
            .iter()
            .find(|o| o.id == id)
            .map(|o| o.store.clone())
    }

    /// Save the mail in the cache of its account (once, a row stays until the send).
    pub(super) fn persist(&mut self, q: &mut Queued) -> anyhow::Result<()> {
        if q.row.is_some() {
            return Ok(());
        }
        let store = self
            .store_for(&q.account)
            .ok_or_else(|| anyhow::anyhow!("no cache for account {}", q.account))?;
        let data = encode(q)?;
        let mut s = store
            .lock()
            .map_err(|_| anyhow::anyhow!("the cache is locked"))?;
        q.row = Some(s.outbox_add(&q.account, &data)?);
        Ok(())
    }

    /// Like persist, but a row that is there gets the new tries, check and refused.
    pub(crate) fn save_row(&mut self, q: &mut Queued) -> anyhow::Result<()> {
        let Some(row) = q.row else {
            return self.persist(q);
        };
        let store = self
            .store_for(&q.account)
            .ok_or_else(|| anyhow::anyhow!("no cache for account {}", q.account))?;
        let data = encode(q)?;
        let mut s = store
            .lock()
            .map_err(|_| anyhow::anyhow!("the cache is locked"))?;
        if !s.outbox_update(row, &data)? {
            // the row went meanwhile (should not), a new one keeps the mail
            q.row = Some(s.outbox_add(&q.account, &data)?);
        }
        Ok(())
    }

    /// Every mail of `account` saved again in its row (after Retry cleared the mark).
    pub(crate) fn save_rows_of(&mut self, account: &str) {
        let mut list = std::mem::take(&mut self.outbox);
        for q in list.iter_mut().filter(|q| q.account == account) {
            if let Err(e) = self.save_row(q) {
                tracing::warn!("outbox: row of a mail of {account} not updated: {e:#}");
            }
        }
        self.outbox = list;
    }

    pub(crate) fn forget_row(&mut self, account: &str, row: Option<i64>) {
        let Some(row) = row else {
            return;
        };
        let Some(store) = self.store_for(account) else {
            return;
        };
        let res = match store.lock() {
            Ok(mut s) => s.outbox_remove(row).map(|_| ()),
            Err(_) => Ok(()),
        };
        if let Err(e) = res {
            tracing::warn!("outbox: row {row} not removed, the mail may go twice: {e}");
        }
    }

    /// The mail is open in a compose but could not be saved as a draft. Its row is the only
    /// copy on disk then, so it stays, marked: the next start shows it and does not send.
    pub(crate) fn hold_row(
        &mut self,
        account: &str,
        row: Option<i64>,
        (kind, draft, dref): (ComposeKind, Draft, Option<DraftRef>),
    ) {
        if row.is_none() {
            return;
        }
        let mut q = Queued {
            row,
            refused: Some("it was open to change it when Kopermail stopped".into()),
            ..fresh(account.to_owned(), kind, draft, dref)
        };
        if let Err(e) = self.save_row(&mut q) {
            tracing::warn!("outbox: row of the opened mail not marked, it can go out at the next start: {e:#}");
        }
    }

    /// At start: the mails that waited in the cache of `account` come back.
    pub(crate) fn load_outbox(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let Some(store) = self.store_for(account) else {
            return;
        };
        let rows = match store.lock().map(|s| s.outbox(account)) {
            Ok(Ok(rows)) => rows,
            Ok(Err(e)) => {
                tracing::warn!("outbox of {account} not read: {e}");
                return;
            }
            Err(_) => return,
        };
        let mut loaded = 0;
        let mut refused = Vec::new();
        let mut merge_told = false;
        for (row, data) in rows {
            let known = self
                .outbox
                .iter()
                .any(|q| q.account == account && q.row == Some(row))
                || self.sending_rows.contains(&(account.to_owned(), row))
                // the mail in its undo seconds, else it goes before the undo time is over
                || self
                    .pending_send
                    .as_ref()
                    .is_some_and(|p| p.q.account == account && p.q.row == Some(row));
            if known {
                continue;
            }
            match decode(&data) {
                Ok(st) => {
                    let mut draft = st.draft;
                    // a v:1 row has no mark, it gets one for the next try
                    ensure_mark(&mut draft);
                    // a merge with thirty wrong addresses: one card is enough, the list has them all
                    if let Some(why) = &st.refused
                        && !(st.merge && std::mem::replace(&mut merge_told, true))
                    {
                        refused.push(why.clone());
                    }
                    self.outbox.push(Queued {
                        account: account.to_owned(),
                        kind: st.kind,
                        draft,
                        dref: st.dref,
                        row: Some(row),
                        tries: st.tries,
                        check: st.check,
                        refused: st.refused,
                        merge: st.merge,
                    });
                    loaded += 1;
                }
                // left in the cache, a later version may read it
                Err(e) => tracing::warn!("outbox row {row} of {account} not readable: {e:#}"),
            }
        }
        if loaded > 0 {
            tracing::info!("outbox: {loaded} mail(s) of {account} wait from before");
            // a running timer may sleep past a mail for later that came back: start over
            self.outbox_timer = None;
            self.ensure_outbox_timer(cx);
            self.flush_outbox_for(account, cx);
            self.resume_merge(cx);
        }
        // refused before the restart: they stay in the Outbox, the bell tells it
        for why in refused {
            self.bell_refused(account, &why, cx);
        }
    }

    /// A removed account: its waiting mails go with its cache.
    pub(crate) fn drop_outbox_of(&mut self, account: &str) -> usize {
        let before = self.outbox.len();
        self.outbox.retain(|q| q.account != account);
        // the one in its undo seconds too, else it still went out after the account was gone
        let undo = self.pending_send.take_if(|p| p.q.account == account).is_some();
        before - self.outbox.len() + usize::from(undo)
    }
}
