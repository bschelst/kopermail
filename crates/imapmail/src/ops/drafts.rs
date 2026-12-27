// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The copies of our drafts in the Drafts folder on the server: save, find and remove.

use async_imap::error::Error;

use super::*;

impl Imap {
    /// The copies of a draft in Drafts, found by its own header (no UIDPLUS needed).
    async fn draft_copies(&mut self, token: &str) -> Result<Option<(String, Vec<u32>)>> {
        let Ok(name) = self.mailbox("drafts").await else {
            return Ok(None);
        };
        let found = self.copies_in(&name, token).await?;
        Ok(Some((name, found)))
    }

    /// The copies of a draft in one folder, that folder is the open one after this.
    async fn copies_in(&mut self, name: &str, token: &str) -> Result<Vec<u32>> {
        let query = copies_search(token)?;
        let s = self.session().await?;
        s.select(name).await?;
        match search::uid_search(s, query).await {
            Ok(uids) => Ok(uids.into_iter().collect()),
            Err(e @ (Error::No(_) | Error::Bad(_))) => Err(anyhow::Error::from(e).context(NoHeaderSearch)),
            Err(e) => Err(e.into()),
        }
    }

    async fn remove_uids(&mut self, from: &str, uids: &[u32]) -> Result<()> {
        if uids.is_empty() {
            return Ok(());
        }
        let set = uid_set(uids);
        if self.is_gmail().await
            && let Ok(trash) = self.mailbox("deleteditems").await
            && trash != from
        {
            // gmail: expunge in a label only takes the label off, the mail stays in
            // All Mail. Into Trash it goes away for real (gmail empties it itself)
            let s = self.session().await?;
            s.uid_mv(&set, &trash).await?;
            return Ok(());
        }
        let s = self.session().await?;
        let _: Vec<_> = s
            .uid_store(&set, "+FLAGS.SILENT (\\Deleted)")
            .await?
            .try_collect()
            .await?;
        // only these, not other mails some program marked deleted
        match s.uid_expunge(&set).await {
            Ok(st) => {
                let _: Vec<_> = st.try_collect().await?;
            }
            Err(e) => tracing::debug!("imap: no UID EXPUNGE, the old draft waits: {e}"),
        }
        Ok(())
    }

    /// The draft into Drafts, the older copy of it out. No Drafts folder is an error:
    /// the caller keeps the draft on the device then.
    pub async fn save_draft(&mut self, token: &str, bytes: &[u8]) -> Result<()> {
        let Ok(name) = self.mailbox("drafts").await else {
            anyhow::bail!("this account has no Drafts folder on the server");
        };
        let old = match self.copies_in(&name, token).await {
            Ok(old) => old,
            // a server that does not search on a header: better a second copy than no save
            Err(e) if no_header_search(&e) => {
                tracing::warn!("imap: the older copy of the draft is not found: {e:#}");
                Vec::new()
            }
            Err(e) => return Err(e),
        };
        let s = self.session().await?;
        // first the new one in, then the old out: a failure never loses the draft
        s.append(&name, Some("(\\Draft \\Seen)"), None, bytes)
            .await?;
        self.remove_uids(&name, &old).await
    }

    /// Is this mail in the Drafts folder?
    pub async fn in_drafts(&mut self, id: &str) -> bool {
        let Some(r) = ids::parse_message_id(id) else {
            return false;
        };
        self.mailbox("drafts").await.is_ok_and(|d| d == r.mailbox)
    }

    /// One mail away for good, without the trash (an old copy of a draft).
    pub async fn remove_message(&mut self, id: &str) -> Result<()> {
        let (r, _) = self.open(id).await?;
        self.remove_uids(&r.mailbox, &[r.uid]).await
    }

    /// The server copy of a draft away (sent or discarded).
    pub async fn drop_draft(&mut self, token: &str) -> Result<()> {
        if let Some((name, old)) = self.draft_copies(token).await? {
            self.remove_uids(&name, &old).await?;
        }
        Ok(())
    }

    /// Every copy of a draft gone, so nobody reads it any more (Encrypt went on). A copy
    /// that stays is an error here, the caller tries again. On gmail the ones that earlier
    /// saves put in the trash go too.
    pub async fn erase_draft(&mut self, token: &str) -> Result<()> {
        let uidplus = self.has("UIDPLUS").await;
        let trash = if self.is_gmail().await {
            Some(self.mailbox("deleteditems").await?)
        } else {
            None
        };
        if let Some((name, uids)) = self.draft_copies(token).await?
            && !uids.is_empty()
        {
            let s = self.session().await?;
            match &trash {
                Some(t) if *t != name => s.uid_mv(uid_set(&uids), t).await?,
                _ => mark_and_expunge(s, &uids, uidplus).await?,
            }
        }
        if let Some(t) = trash {
            let left = self.copies_in(&t, token).await?;
            let s = self.session().await?;
            mark_and_expunge(s, &left, uidplus).await?;
        }
        Ok(())
    }
}

/// The server refused to search on the header of our drafts, the connection is fine.
#[derive(Debug)]
struct NoHeaderSearch;

impl std::fmt::Display for NoHeaderSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the server can not search for the draft")
    }
}

/// Only that. A other refusal (Drafts can not be opened, a move that fails) is a real error.
pub(crate) fn no_header_search(e: &anyhow::Error) -> bool {
    e.downcast_ref::<NoHeaderSearch>().is_some()
}

/// The search for the copies of a draft. The token goes in a command: only the chars an id
/// of ours has, a quote or a line end would end the string and add own commands.
fn copies_search(token: &str) -> Result<String> {
    let ours = !token.is_empty()
        && token.len() <= 200
        && token.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    anyhow::ensure!(ours, "not a draft of this app");
    Ok(format!("HEADER {DRAFT_HEADER} \"{token}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_id_of_ours_goes_in_the_search() {
        assert!(copies_search("draft-1.a_b").unwrap().ends_with("\"draft-1.a_b\""));
        for bad in ["", "a\" ALL", "a\r\nx LOGOUT", "a b"] {
            assert!(copies_search(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_a_refused_search_is_let_through() {
        let e = anyhow::Error::from(Error::No("what".into())).context(NoHeaderSearch);
        assert!(no_header_search(&e));
        // what was refused stays readable for the caller
        assert!(matches!(e.downcast_ref::<Error>(), Some(Error::No(_))));
        assert!(!no_header_search(&Error::No("no such folder".into()).into()));
        assert!(!no_header_search(&Error::ConnectionLost.into()));
    }

    #[test]
    fn more_uids_are_one_set() {
        assert_eq!(uid_set(&[4, 7, 9]), "4,7,9");
    }
}
