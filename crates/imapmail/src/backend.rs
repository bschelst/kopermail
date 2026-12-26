// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What a mailbox has to answer so the request code works on it: the imap server, or
//! the local mailbox of a pop3 account. The drafts and sending sit on top of this.

use anyhow::Result;
use serde_json::Value;

use crate::filter::ListFilter;
use crate::auth::Auth;
use crate::conn::Account;
use crate::ops::Imap;

pub(crate) trait Backend {
    fn account(&self) -> &Account;
    fn auth(&self) -> &Auth;
    fn me(&self) -> Value;
    /// after an error: the connection (if any) is made again next time
    fn reset(&mut self);
    async fn raw(&mut self, id: &str) -> Result<std::sync::Arc<Vec<u8>>>;
    /// the whole mail for export and source, refused over MAX_MAIL (pop has its mails
    /// local and capped at download already)
    async fn raw_capped(&mut self, id: &str) -> Result<Vec<u8>> {
        let raw = self.raw(id).await?;
        let max = crate::pop::client::MAX_MAIL;
        if raw.len() as u64 > max {
            anyhow::bail!("the mail is bigger than {} MB", max / (1024 * 1024));
        }
        Ok(std::sync::Arc::unwrap_or_clone(raw))
    }
    /// only the header part of a mail, for the header check. Default cuts it from the
    /// whole mail (pop has it local anyway)
    async fn header(&mut self, id: &str) -> Result<Vec<u8>> {
        let raw = self.raw_capped(id).await?;
        Ok(crate::convert::header_bytes(&raw).to_vec())
    }
    async fn message(&mut self, id: &str) -> Result<Value>;
    async fn keep_sent(&mut self, bytes: &[u8]) -> Result<()>;
    /// a whole mail put into a folder as it is (a copy out of a .pst)
    async fn import(&mut self, folder: &str, bytes: &[u8], seen: bool, flagged: bool) -> Result<()>;
    /// a new folder (top or under `parent`), returns its json with the Id. Pop has only
    /// its fixed folders.
    async fn create_folder(&mut self, _parent: Option<&str>, _name: &str) -> Result<Value> {
        anyhow::bail!("this account has fixed folders, a new folder can not be made")
    }
    async fn mark_answered(&mut self, id: &str) -> Result<()>;
    async fn save_draft(&mut self, token: &str, bytes: &[u8]) -> Result<()>;
    async fn drop_draft(&mut self, token: &str) -> Result<()>;
    async fn remove_message(&mut self, id: &str) -> Result<()>;
    /// like the two above, but a copy that stays readable somewhere is an error
    async fn erase_draft(&mut self, token: &str) -> Result<()> {
        self.drop_draft(token).await
    }
    async fn erase_message(&mut self, id: &str) -> Result<()> {
        self.remove_message(id).await
    }
    async fn in_drafts(&mut self, id: &str) -> bool;
    async fn quota(&mut self) -> Result<Value>;
    async fn folders(&mut self, parent: Option<&str>) -> Result<Value>;
    async fn folder(&mut self, id: &str) -> Result<Value>;
    async fn messages(
        &mut self,
        folder: &str,
        filter: Option<&ListFilter>,
        top: u32,
        skip: u32,
    ) -> Result<Value>;
    async fn search(&mut self, text: &str, top: u32, operators: bool) -> Result<Value>;
    async fn patch(&mut self, id: &str, body: &Value) -> Result<()>;
    async fn move_to(&mut self, id: &str, dest: &str) -> Result<()>;
    async fn delete(&mut self, id: &str) -> Result<()>;
    /// the category names found on the mails, for the master list (it has none itself)
    async fn categories_in_use(&mut self) -> Result<Vec<String>>;
}

impl Backend for Imap {
    fn account(&self) -> &Account {
        Imap::account(self)
    }
    fn auth(&self) -> &Auth {
        Imap::auth(self)
    }
    fn me(&self) -> Value {
        Imap::me(self)
    }
    fn reset(&mut self) {
        Imap::reset(self)
    }
    async fn raw(&mut self, id: &str) -> Result<std::sync::Arc<Vec<u8>>> {
        Imap::raw(self, id).await
    }
    async fn raw_capped(&mut self, id: &str) -> Result<Vec<u8>> {
        Imap::raw_capped(self, id).await
    }
    async fn header(&mut self, id: &str) -> Result<Vec<u8>> {
        Imap::header(self, id).await
    }
    async fn message(&mut self, id: &str) -> Result<Value> {
        Imap::message(self, id).await
    }
    async fn keep_sent(&mut self, bytes: &[u8]) -> Result<()> {
        Imap::keep_sent(self, bytes).await
    }
    async fn import(&mut self, folder: &str, bytes: &[u8], seen: bool, flagged: bool) -> Result<()> {
        Imap::import(self, folder, bytes, seen, flagged).await
    }
    async fn create_folder(&mut self, parent: Option<&str>, name: &str) -> Result<Value> {
        Imap::create_folder(self, parent, name).await
    }
    async fn mark_answered(&mut self, id: &str) -> Result<()> {
        Imap::mark_answered(self, id).await
    }
    async fn save_draft(&mut self, token: &str, bytes: &[u8]) -> Result<()> {
        Imap::save_draft(self, token, bytes).await
    }
    async fn drop_draft(&mut self, token: &str) -> Result<()> {
        Imap::drop_draft(self, token).await
    }
    async fn remove_message(&mut self, id: &str) -> Result<()> {
        Imap::remove_message(self, id).await
    }
    async fn erase_draft(&mut self, token: &str) -> Result<()> {
        Imap::erase_draft(self, token).await
    }
    async fn erase_message(&mut self, id: &str) -> Result<()> {
        Imap::delete(self, id).await
    }
    async fn in_drafts(&mut self, id: &str) -> bool {
        Imap::in_drafts(self, id).await
    }
    async fn quota(&mut self) -> Result<Value> {
        Imap::quota(self).await
    }
    async fn folders(&mut self, parent: Option<&str>) -> Result<Value> {
        Imap::folders(self, parent).await
    }
    async fn folder(&mut self, id: &str) -> Result<Value> {
        Imap::folder(self, id).await
    }
    async fn messages(
        &mut self,
        folder: &str,
        filter: Option<&ListFilter>,
        top: u32,
        skip: u32,
    ) -> Result<Value> {
        Imap::messages(self, folder, filter, top, skip).await
    }
    async fn search(&mut self, text: &str, top: u32, operators: bool) -> Result<Value> {
        Imap::search(self, text, top, operators).await
    }
    async fn patch(&mut self, id: &str, body: &Value) -> Result<()> {
        Imap::patch(self, id, body).await
    }
    async fn move_to(&mut self, id: &str, dest: &str) -> Result<()> {
        Imap::move_to(self, id, dest).await
    }
    async fn delete(&mut self, id: &str) -> Result<()> {
        Imap::delete(self, id).await
    }
    async fn categories_in_use(&mut self) -> Result<Vec<String>> {
        Imap::categories_in_use(self).await
    }
}
