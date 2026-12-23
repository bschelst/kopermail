// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The copies of our drafts in the Drafts folder on the server: save, find and remove.

use super::*;

impl Imap {
    /// The copies of a draft in Drafts, found by its own header (no UIDPLUS needed).
    async fn draft_copies(&mut self, token: &str) -> Result<Option<(String, Vec<u32>)>> {
        // the token goes in a search command: only the chars an id of ours has, a quote
        // or a line end would end the string and add own commands
        if token.is_empty()
            || token.len() > 200
            || !token.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            anyhow::bail!("not a draft of this app");
        }
        let Ok(name) = self.mailbox("drafts").await else {
            return Ok(None);
        };
        let s = self.session().await?;
        s.select(&name).await?;
        let found = s
            .uid_search(format!("HEADER {DRAFT_HEADER} \"{token}\""))
            .await?;
        Ok(Some((name, found.into_iter().collect())))
    }

    async fn remove_uids(&mut self, from: &str, uids: &[u32]) -> Result<()> {
        if uids.is_empty() {
            return Ok(());
        }
        let set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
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
        let Some((name, old)) = self.draft_copies(token).await? else {
            anyhow::bail!("this account has no Drafts folder on the server");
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
}
