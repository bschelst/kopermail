// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The imap side of each request: folders, the list of a folder, one mail, flags,
//! move and delete. One connection, made again when it broke.

use anyhow::{Context, Result, bail};
use futures_util::TryStreamExt as _;
use serde_json::{Value, json};
use outlook_core::search_query::Query;

use crate::auth::Auth;
use crate::conn::{Account, Session, connect};
use crate::convert::{self, Flags};
use crate::filter::ListFilter;
use crate::ids::{self, MsgRef};
use crate::keywords;
use crate::refusal::{Never, NoLogin};

mod drafts;
mod filtered;
mod search;

pub(crate) use drafts::no_header_search;

/// the header a saved draft carries, so the next save finds and replaces it
pub const DRAFT_HEADER: &str = "X-Kopermail-Draft";

/// how long a folder list is used again before it is asked anew
const FOLDERS_FRESH: std::time::Duration = std::time::Duration::from_secs(60);
/// most folders read, a mailbox with more is cut
const MAX_FOLDERS: usize = 2000;
/// the start of a mail fetched for the list: header and some text for the preview
const LIST_PART: &str =
    "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.2048>)";

#[derive(Debug, Clone)]
struct Folder {
    name: String,
    delimiter: Option<String>,
    /// well-known role: inbox, sentitems, drafts, deleteditems, junkemail, archive
    role: Option<&'static str>,
}

pub struct Imap {
    account: Account,
    auth: Auth,
    session: Option<Session>,
    /// gmail (X-GM-EXT-1): an expunge in a label only archives, so delete goes via Trash
    gmail: Option<bool>,
    /// the capabilities of this session (upper case atoms), asked once
    caps: Option<Vec<String>>,
    folders: Option<(std::time::Instant, Vec<Folder>)>,
    /// the last whole mail: opening it, its files and pictures ask it a few times
    /// right after each other (a uid never gets other content, so this is safe)
    last_raw: LastRaw,
}

/// how long the last mail is kept, and up to what size. Microsoft 365 takes 150 MB at most
/// and others less, so all files of any normal mail come out of one download
const RAW_KEEP: std::time::Duration = std::time::Duration::from_secs(120);
const RAW_KEEP_MAX: usize = 160 * 1024 * 1024;

struct RawMail {
    id: String,
    at: std::time::Instant,
    /// shared, a copy per file of a mail of 150 MB is a lot
    bytes: std::sync::Arc<Vec<u8>>,
}

/// The one mail that is kept. A timer takes it away: it can be big, and without a next
/// request it stayed in memory as long as the app ran.
struct LastRaw {
    slot: std::sync::Arc<std::sync::Mutex<Option<RawMail>>>,
    keep: std::time::Duration,
    max: usize,
}

impl LastRaw {
    fn new(keep: std::time::Duration, max: usize) -> Self {
        Self { slot: Default::default(), keep, max }
    }

    fn get(&self, id: &str) -> Option<std::sync::Arc<Vec<u8>>> {
        let slot = self.slot.lock().ok()?;
        slot.as_ref()
            .filter(|m| m.id == id && m.at.elapsed() < self.keep)
            .map(|m| m.bytes.clone())
    }

    fn clear(&self) {
        if let Ok(mut slot) = self.slot.lock() {
            *slot = None;
        }
    }

    /// Has to run in tokio, for the timer.
    fn put(&self, id: &str, bytes: std::sync::Arc<Vec<u8>>) {
        if bytes.len() > self.max {
            return;
        }
        let at = std::time::Instant::now();
        if let Ok(mut slot) = self.slot.lock() {
            *slot = Some(RawMail { id: id.to_owned(), at, bytes });
        }
        // weak: the account can be gone before the time is over
        let (slot, keep) = (std::sync::Arc::downgrade(&self.slot), self.keep);
        tokio::spawn(async move {
            tokio::time::sleep(keep).await;
            if let Some(slot) = slot.upgrade()
                && let Ok(mut slot) = slot.lock()
                && slot.as_ref().is_some_and(|m| m.at == at)
            {
                *slot = None;
            }
        });
    }
}

fn role_of(name: &str, attrs: &[String]) -> Option<&'static str> {
    let has = |a: &str| attrs.iter().any(|x| x.contains(a));
    let lower = name.to_ascii_lowercase();
    if lower == "inbox" {
        Some("inbox")
    } else if has("sent") {
        Some("sentitems")
    } else if has("drafts") {
        Some("drafts")
    } else if has("trash") {
        Some("deleteditems")
    } else if has("junk") {
        Some("junkemail")
    } else if has("archive") {
        Some("archive")
    } else {
        // servers without special-use: the usual names
        let leaf = lower.rsplit(['/', '.']).next().unwrap_or(&lower);
        match leaf {
            "sent" | "sent items" | "sent mail" | "sent messages" => Some("sentitems"),
            "drafts" => Some("drafts"),
            "trash" | "deleted items" | "deleted messages" | "bin" => Some("deleteditems"),
            "junk" | "spam" | "junk e-mail" => Some("junkemail"),
            "archive" => Some("archive"),
            _ => None,
        }
    }
}

/// Who is under who, made once per list. Looking it up again for every folder took
/// almost a second with 1000 folders.
struct Tree<'a> {
    names: std::collections::HashSet<&'a str>,
    children: std::collections::HashMap<&'a str, usize>,
}

impl<'a> Tree<'a> {
    fn of(all: &'a [Folder]) -> Self {
        let mut tree = Self {
            names: all.iter().map(|f| f.name.as_str()).collect(),
            children: Default::default(),
        };
        for f in all {
            if let Some(p) = tree.parent(f) {
                *tree.children.entry(p).or_default() += 1;
            }
        }
        tree
    }

    /// None at the top, also when the parent is not in the list (a noselect one)
    fn parent<'f>(&self, f: &'f Folder) -> Option<&'f str> {
        let (parent, _) = f.name.rsplit_once(f.delimiter.as_deref()?)?;
        self.names.contains(parent).then_some(parent)
    }

    fn children(&self, name: &str) -> usize {
        self.children.get(name).copied().unwrap_or(0)
    }
}

impl Imap {
    pub fn new(account: Account, auth: Auth) -> Self {
        Self {
            account,
            auth,
            session: None,
            gmail: None,
            caps: None,
            folders: None,
            last_raw: LastRaw::new(RAW_KEEP, RAW_KEEP_MAX),
        }
    }

    async fn session(&mut self) -> Result<&mut Session> {
        if self.session.is_none() {
            let login = self.auth.login().await.map_err(|e| NoLogin(format!("{e:#}")))?;
            match connect(&self.account, &login).await {
                Ok(s) => self.session = Some(s),
                Err(e) => {
                    // a refused token: the next try asks google a fresh one
                    self.auth.forget_token().await;
                    return Err(NoLogin(format!("{e:#}")).into());
                }
            }
        }
        self.session.as_mut().context("no imap connection")
    }

    /// After an error the connection is dropped, the next request makes a new one.
    pub fn reset(&mut self) {
        self.session = None;
        self.gmail = None;
        self.caps = None;
    }

    /// The server says it has this capability (MOVE, UIDPLUS). Asked once per session.
    async fn has(&mut self, cap: &str) -> bool {
        if self.caps.is_none() {
            let Ok(s) = self.session().await else {
                return false;
            };
            // an error is not kept: the next call asks again iso missing MOVE all session
            let Ok(caps) = s.capabilities().await else {
                return false;
            };
            let list = caps
                .iter()
                .filter_map(|c| match c {
                    async_imap::types::Capability::Atom(a) => Some(a.to_ascii_uppercase()),
                    _ => None,
                })
                .collect();
            self.caps = Some(list);
        }
        self.caps.as_ref().is_some_and(|l| l.iter().any(|c| c == cap))
    }

    pub fn account(&self) -> &Account {
        &self.account
    }

    pub fn auth(&self) -> &Auth {
        &self.auth
    }

    /// Is this gmail (X-GM-EXT-1 in the capabilities)? Asked once per session.
    async fn is_gmail(&mut self) -> bool {
        if let Some(g) = self.gmail {
            return g;
        }
        let Ok(s) = self.session().await else {
            return false;
        };
        let g = match s.capabilities().await {
            Ok(caps) => caps.iter().any(|c| match c {
                async_imap::types::Capability::Atom(a) => a.eq_ignore_ascii_case("X-GM-EXT-1"),
                _ => false,
            }),
            Err(_) => false,
        };
        self.gmail = Some(g);
        g
    }

    pub fn me(&self) -> Value {
        json!({"DisplayName": self.account.name, "EmailAddress": self.account.address})
    }

    async fn folder_list(&mut self) -> Result<Vec<Folder>> {
        if let Some((at, f)) = &self.folders
            && at.elapsed() < FOLDERS_FRESH
        {
            return Ok(f.clone());
        }
        let s = self.session().await?;
        let names: Vec<_> = s.list(Some(""), Some("*")).await?.try_collect().await?;
        let mut out = Vec::new();
        for n in names.iter().take(MAX_FOLDERS) {
            let attrs: Vec<String> = n
                .attributes()
                .iter()
                .map(|a| format!("{a:?}").to_ascii_lowercase())
                .collect();
            if attrs
                .iter()
                .any(|a| a.contains("noselect") || a.contains("nonexistent"))
            {
                continue;
            }
            out.push(Folder {
                name: n.name().to_owned(),
                delimiter: n.delimiter().map(str::to_owned),
                role: role_of(n.name(), &attrs),
            });
        }
        self.folders = Some((std::time::Instant::now(), out.clone()));
        Ok(out)
    }

    /// (unread, all mails) of a mailbox, zeros when the server does not answer
    async fn counts(&mut self, mailbox: &str) -> (u32, u32) {
        let Ok(s) = self.session().await else {
            return (0, 0);
        };
        // MESSAGES is plain rfc 3501, every server has it: the total for the stats page
        match s.status(mailbox, "(UNSEEN MESSAGES)").await {
            Ok(m) => (m.unseen.unwrap_or(0), m.exists),
            Err(e) => {
                tracing::debug!("imap status: {e}");
                (0, 0)
            }
        }
    }

    async fn folder_json(&mut self, f: &Folder, children: usize) -> Value {
        let (unread, total) = self.counts(&f.name).await;
        json!({
            "Id": ids::folder_id(&f.name),
            "DisplayName": ids::display_name(f.name.rsplit(f.delimiter.as_deref().unwrap_or("\u{0}")).next().unwrap_or(&f.name)),
            "UnreadItemCount": unread,
            "TotalItemCount": total,
            "ChildFolderCount": children,
        })
    }

    /// Top level (parent None) or the children of one folder.
    pub async fn folders(&mut self, parent: Option<&str>) -> Result<Value> {
        let all = self.folder_list().await?;
        let parent_name = match parent {
            Some(id) => Some(self.mailbox(id).await?),
            None => None,
        };
        let tree = Tree::of(&all);
        let mut value = Vec::new();
        for f in all.iter().filter(|f| tree.parent(f) == parent_name.as_deref()) {
            value.push(self.folder_json(f, tree.children(&f.name)).await);
        }
        Ok(json!({ "value": value }))
    }

    /// The size of the mailbox from GETQUOTAROOT INBOX, as json for the mail code.
    /// No QUOTA on the server: Used is null, the size stays unknown.
    pub async fn quota(&mut self) -> Result<Value> {
        let s = self.session().await?;
        let caps = s.capabilities().await.context("no capability list")?;
        let has = caps.iter().any(|c| match c {
            async_imap::types::Capability::Atom(a) => {
                let a = a.to_ascii_uppercase();
                a == "QUOTA" || a.starts_with("QUOTA=")
            }
            _ => false,
        });
        if !has {
            return Ok(crate::quota::answer(None));
        }
        let (_, quotas) = s.get_quota_root("INBOX").await.context("GETQUOTAROOT failed")?;
        Ok(crate::quota::answer(crate::quota::storage(&quotas)))
    }

    /// A folder id, or a well-known name, to its mailbox.
    pub async fn mailbox(&mut self, id: &str) -> Result<String> {
        if let Some(m) = ids::mailbox_of(id) {
            return Ok(m);
        }
        let wanted = id.to_ascii_lowercase();
        let all = self.folder_list().await?;
        all.iter()
            .find(|f| f.role == Some(wanted.as_str()))
            .map(|f| f.name.clone())
            .ok_or_else(|| Never(format!("this account has no {wanted} folder")).into())
    }

    /// A mailbox by what the user typed after in: a role (inbox, sent ...), the whole
    /// name or its last part, case blind.
    async fn mailbox_named(&mut self, typed: &str) -> Result<String> {
        let want = typed.to_lowercase();
        let role = match want.as_str() {
            "sent" => "sentitems",
            "trash" | "deleted" => "deleteditems",
            "junk" | "spam" => "junkemail",
            other => other,
        };
        let all = self.folder_list().await?;
        all.iter()
            .find(|f| f.role == Some(role))
            // the names people type are the shown ones: "Envoyés", not "Envoy&AOk-s"
            .or_else(|| all.iter().find(|f| ids::display_name(&f.name).to_lowercase() == want))
            .or_else(|| {
                all.iter().find(|f| {
                    let shown = ids::display_name(&f.name);
                    let last = match f.delimiter.as_deref() {
                        Some(d) if !d.is_empty() => shown.rsplit(d).next().unwrap_or(&shown).to_owned(),
                        _ => shown.clone(),
                    };
                    last.to_lowercase() == want
                })
            })
            .map(|f| f.name.clone())
            .with_context(|| format!("no folder called {typed}"))
    }

    pub async fn folder(&mut self, id: &str) -> Result<Value> {
        let name = self.mailbox(id).await?;
        let (unread, total) = self.counts(&name).await;
        Ok(json!({"Id": ids::folder_id(&name), "UnreadItemCount": unread, "TotalItemCount": total}))
    }

    /// The newest mails of a folder, newest first, `skip` of the newest left out.
    pub async fn messages(
        &mut self,
        folder: &str,
        filter: Option<&ListFilter>,
        top: u32,
        skip: u32,
    ) -> Result<Value> {
        if let Some(f) = filter {
            return self.messages_where(folder, f, top, skip).await;
        }
        let name = self.mailbox(folder).await?;
        let folder_id = ids::folder_id(&name);
        let s = self.session().await?;
        let mb = s.select(&name).await?;
        let validity = mb.uid_validity.unwrap_or(0);
        let last = mb.exists.saturating_sub(skip);
        if last == 0 {
            return Ok(match skip {
                0 => json!({"value": [], (ids::ALL_IDS): []}),
                _ => json!({"value": []}),
            });
        }
        let first = last.saturating_sub(top - 1).max(1);
        let fetched: Vec<_> = s
            .fetch(format!("{first}:{last}"), LIST_PART)
            .await?
            .try_collect()
            .await?;
        let mut rows: Vec<(i64, Value)> = fetched
            .iter()
            .filter_map(|f| {
                let uid = f.uid?;
                let fl = flags_of(f);
                let ts = f.internal_date().map(|d| d.timestamp()).unwrap_or(0);
                let mut raw = f.header().unwrap_or_default().to_vec();
                raw.extend_from_slice(f.text().unwrap_or_default());
                let id = ids::message_id(&MsgRef {
                    mailbox: name.clone(),
                    validity,
                    uid,
                });
                Some((ts, convert::summary(&id, &folder_id, &raw, &fl, ts, f.size)))
            })
            .collect();
        rows.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
        let value: Vec<Value> = rows.into_iter().map(|(_, v)| v).collect();
        if skip > 0 {
            return Ok(json!({ "value": value }));
        }
        // the page goes by arrival and not by date, so only the whole list says what is gone
        let all = if mb.exists <= ids::MAX_ALL_IDS {
            match search::uid_search(s, "ALL").await {
                // there are mails in it (exists), so this answer is not right
                Ok(uids) if uids.is_empty() => {
                    tracing::debug!("imap: an empty list of all mails, the folder has {}", mb.exists);
                    Value::Null
                }
                Ok(uids) => json!(
                    uids.into_iter()
                        .map(|uid| ids::message_id(&MsgRef { mailbox: name.clone(), validity, uid }))
                        .collect::<Vec<_>>()
                ),
                Err(e) => {
                    tracing::debug!("imap: no list of all mails: {e}");
                    Value::Null
                }
            }
        } else {
            Value::Null
        };
        Ok(json!({"value": value, (ids::ALL_IDS): all}))
    }

    /// Select the mailbox of a mail and check the uid still means the same mail.
    async fn open(&mut self, id: &str) -> Result<(MsgRef, &mut Session)> {
        let (r, _, s) = self.open_mailbox(id).await?;
        Ok((r, s))
    }

    /// Like open, with what SELECT told of the mailbox (its PERMANENTFLAGS).
    async fn open_mailbox(
        &mut self,
        id: &str,
    ) -> Result<(MsgRef, async_imap::types::Mailbox, &mut Session)> {
        let r = ids::parse_message_id(id).context("not a mail of this account")?;
        let s = self.session().await?;
        let mb = s.select(&r.mailbox).await?;
        if mb.uid_validity.unwrap_or(0) != r.validity {
            bail!("the folder changed on the server, sync again");
        }
        Ok((r, mb, s))
    }

    /// The whole mail as it is on the server.
    pub async fn raw(&mut self, id: &str) -> Result<std::sync::Arc<Vec<u8>>> {
        if let Some(bytes) = self.last_raw.get(id) {
            return Ok(bytes);
        }
        // first away with the old one, never two big mails at once
        self.last_raw.clear();
        let bytes = std::sync::Arc::new(self.fetch_raw(id, None).await?);
        self.last_raw.put(id, bytes.clone());
        Ok(bytes)
    }

    /// The whole mail as text for export and source, at most MAX_MAIL bytes.
    pub async fn raw_capped(&mut self, id: &str) -> Result<Vec<u8>> {
        self.fetch_raw(id, Some(crate::pop::client::MAX_MAIL)).await
    }

    /// Only the headers of a mail, not the body. Capped too, a header block of
    /// megabytes is no header
    pub async fn header(&mut self, id: &str) -> Result<Vec<u8>> {
        let (r, s) = self.open(id).await?;
        let fetched: Vec<_> = s
            .uid_fetch(
                r.uid.to_string(),
                format!("(UID BODY.PEEK[HEADER]<0.{}>)", crate::convert::MAX_HEADER),
            )
            .await?
            .try_collect()
            .await?;
        let head = fetched
            .iter()
            .find_map(|f| f.header())
            .context("the mail is not on the server anymore")?;
        Ok(head[..head.len().min(crate::convert::MAX_HEADER)].to_vec())
    }

    async fn fetch_raw(&mut self, id: &str, cap: Option<u64>) -> Result<Vec<u8>> {
        let (r, s) = self.open(id).await?;
        // with a cap only a part of one byte over it is asked: a server that lies about
        // the size can not make us load a mail of gigabytes
        let what = match cap {
            Some(max) => format!("(UID BODY.PEEK[]<0.{}>)", max + 1),
            None => "(UID BODY.PEEK[])".to_owned(),
        };
        let fetched: Vec<_> = s
            .uid_fetch(r.uid.to_string(), what)
            .await?
            .try_collect()
            .await?;
        let body = fetched
            .iter()
            .find_map(|f| f.body())
            .context("the mail is not on the server anymore")?;
        if let Some(max) = cap
            && body.len() as u64 > max
        {
            anyhow::bail!("the mail is bigger than {} MB", max / (1024 * 1024));
        }
        Ok(body.to_vec())
    }

    /// A sent mail into Sent (marked read). No Sent folder: nothing, the mail did go out.
    pub async fn keep_sent(&mut self, bytes: &[u8]) -> Result<()> {
        // gmail keeps a copy of what went out by itself, others need one in Sent
        let host = self.account.smtp_host.to_ascii_lowercase();
        if host == "gmail.com" || host.ends_with(".gmail.com") || host.ends_with(".googlemail.com") {
            return Ok(());
        }
        let Ok(sent) = self.mailbox("sentitems").await else {
            tracing::debug!("imap: no sent folder, no copy kept");
            return Ok(());
        };
        let s = self.session().await?;
        s.append(&sent, Some("(\\Seen)"), None, bytes).await?;
        Ok(())
    }

    /// A whole mail into a folder, with its read and flag state and its own date (a copy
    /// out of a .pst).
    /// A new mailbox at the top or under a folder. When it is there already, that one.
    pub async fn create_folder(&mut self, parent: Option<&str>, name: &str) -> Result<Value> {
        let name = name.trim();
        if !folder_name_ok(name) {
            bail!("no good folder name");
        }
        let all = self.folder_list().await?;
        let parent_name = match parent {
            Some(id) => Some(self.mailbox(id).await?),
            None => None,
        };
        // the delimiter of the server, from the parent or else any folder
        let delim = parent_name
            .as_ref()
            .and_then(|p| all.iter().find(|f| &f.name == p))
            .or_else(|| all.first())
            .and_then(|f| f.delimiter.clone())
            .filter(|d| !d.is_empty());
        if let Some(d) = delim.as_deref()
            && name.contains(d)
        {
            bail!("a folder name can not have {d} in it");
        }
        let leaf = ids::encode_mailbox(name);
        let full = match (parent_name, delim) {
            (Some(p), Some(d)) => format!("{p}{d}{leaf}"),
            (Some(_), None) => bail!("this server has no subfolders"),
            (None, _) => leaf,
        };
        if !all.iter().any(|f| f.name == full) {
            let s = self.session().await?;
            s.create(&full)
                .await
                .with_context(|| format!("the server made no folder {name}"))?;
            self.folders = None;
        }
        Ok(json!({"Id": ids::folder_id(&full), "DisplayName": name}))
    }

    pub async fn import(&mut self, folder: &str, bytes: &[u8], seen: bool, flagged: bool) -> Result<()> {
        let name = self.mailbox(folder).await?;
        let flags = match (seen, flagged) {
            (true, true) => "(\\Seen \\Flagged)",
            (true, false) => "(\\Seen)",
            (false, true) => "(\\Flagged)",
            (false, false) => "()",
        };
        let date = crate::convert::mail_date(bytes)
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|d| format!("\"{}\"", d.format("%d-%b-%Y %H:%M:%S +0000")));
        let s = self.session().await?;
        s.append(&name, Some(flags), date.as_deref(), bytes).await?;
        Ok(())
    }

    /// The mail that was answered gets the answered flag, like other mail programs do.
    pub async fn mark_answered(&mut self, id: &str) -> Result<()> {
        let (r, s) = self.open(id).await?;
        let _: Vec<_> = s
            .uid_store(r.uid.to_string(), "+FLAGS.SILENT (\\Answered)")
            .await?
            .try_collect()
            .await?;
        Ok(())
    }

    pub async fn message(&mut self, id: &str) -> Result<Value> {
        let (r, s) = self.open(id).await?;
        let fetched: Vec<_> = s
            .uid_fetch(r.uid.to_string(), "(UID FLAGS BODY.PEEK[])")
            .await?
            .try_collect()
            .await?;
        let f = fetched
            .iter()
            .find(|f| f.body().is_some())
            .context("the mail is not on the server anymore")?;
        let mut v = convert::full(id, f.body().unwrap_or_default())
            .context("the mail could not be read")?;
        if let Some(m) = v.as_object_mut() {
            m.insert("Categories".into(), json!(flags_of(f).categories));
        }
        Ok(v)
    }

    pub async fn patch(&mut self, id: &str, body: &Value) -> Result<()> {
        let mut changes = Vec::new();
        if let Some(read) = body.get("IsRead").and_then(Value::as_bool) {
            changes.push(format!(
                "{}FLAGS.SILENT (\\Seen)",
                if read { "+" } else { "-" }
            ));
        }
        if let Some(st) = body.pointer("/Flag/FlagStatus").and_then(Value::as_str) {
            let on = st.eq_ignore_ascii_case("flagged");
            changes.push(format!(
                "{}FLAGS.SILENT (\\Flagged)",
                if on { "+" } else { "-" }
            ));
        }
        // checked before anything goes to the server
        let wanted = keywords::wanted(body)?;
        if changes.is_empty() && wanted.is_none() {
            // focused...: imap has no such thing, nothing to do
            return Ok(());
        }
        let (r, mb, s) = self.open_mailbox(id).await?;
        if let Some(wanted) = wanted {
            let fetched: Vec<_> = s
                .uid_fetch(r.uid.to_string(), "(UID FLAGS)")
                .await?
                .try_collect()
                .await?;
            let f = fetched
                .iter()
                .find(|f| f.uid == Some(r.uid))
                .context("the mail is not on the server anymore")?;
            let (add, remove) = keywords::diff(&keywords::custom_flags(f.flags()), &wanted);
            if !add.is_empty() && !keywords::can_keep(&mb.permanent_flags, &add) {
                return Err(keywords::cant_keep());
            }
            // keywords are atoms only (keywords.rs), so they go in the command as they are
            if !add.is_empty() {
                changes.push(format!("+FLAGS.SILENT ({})", add.join(" ")));
            }
            if !remove.is_empty() {
                changes.push(format!("-FLAGS.SILENT ({})", remove.join(" ")));
            }
        }
        for c in changes {
            let _: Vec<_> = s
                .uid_store(r.uid.to_string(), c)
                .await?
                .try_collect()
                .await?;
        }
        Ok(())
    }

    /// The categories the server knows: the keywords in the FLAGS of the inbox (dovecot
    /// and most others list every keyword used in that mailbox there).
    pub async fn categories_in_use(&mut self) -> Result<Vec<String>> {
        let inbox = self.mailbox("inbox").await?;
        let s = self.session().await?;
        let mb = s.examine(&inbox).await?;
        let custom = keywords::custom_flags(mb.flags.into_iter());
        Ok(custom.iter().filter_map(|k| keywords::name_of(k)).take(200).collect())
    }

    pub async fn move_to(&mut self, id: &str, dest: &str) -> Result<()> {
        let target = self.mailbox(dest).await?;
        // asked before the folder is opened (that borrows the session)
        let (can_move, uidplus) = (self.has("MOVE").await, self.has("UIDPLUS").await);
        let (r, s) = self.open(id).await?;
        if r.mailbox == target {
            return Ok(());
        }
        if can_move {
            // an error here (time out, quota) is an error, no copy of it is made
            s.uid_mv(r.uid.to_string(), &target).await?;
            return Ok(());
        }
        // no MOVE on this server: copy, mark deleted, expunge only this one. Without UIDPLUS
        // that only works when no other mail there is marked: asked before the copy, else a
        // stop after it leaves the mail in both folders and a retry copies it again
        if !uidplus && others_marked(s, &[r.uid]).await? {
            return Err(Never(OTHERS_MARKED.into()).into());
        }
        s.uid_copy(r.uid.to_string(), &target).await?;
        let _: Vec<_> = s
            .uid_store(r.uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
            .await?
            .try_collect()
            .await?;
        expunge_these(s, &[r.uid], uidplus).await
    }

    /// Gone for good, from any folder. The normal delete is a move to Deleted Items and
    /// comes in as a move, so this never stops at the trash.
    pub async fn delete(&mut self, id: &str) -> Result<()> {
        let r = ids::parse_message_id(id).context("not a mail of this account")?;
        if self.is_gmail().await {
            let trash = self.mailbox("deleteditems").await?;
            if trash != r.mailbox {
                return self.delete_on_gmail(id, &trash).await;
            }
        }
        let uidplus = self.has("UIDPLUS").await;
        let (r, s) = self.open(id).await?;
        mark_and_expunge(s, &[r.uid], uidplus).await
    }

    /// Gmail: an expunge only takes the label off, the mail stays in All Mail. So first to
    /// the trash and out of there, found back by the number gmail gives every mail.
    async fn delete_on_gmail(&mut self, id: &str, trash: &str) -> Result<()> {
        let uidplus = self.has("UIDPLUS").await;
        let (r, s) = self.open(id).await?;
        let fetched: Vec<_> = s
            .uid_fetch(r.uid.to_string(), "(UID X-GM-MSGID)")
            .await?
            .try_collect()
            .await?;
        // not there anymore: an earlier try, or the phone, did it already
        let Some(f) = fetched.iter().find(|f| f.uid == Some(r.uid)) else {
            return Ok(());
        };
        let gm = *f.gmail_msg_id().context("gmail gave no number for this mail")?;
        s.uid_mv(r.uid.to_string(), trash).await?;
        s.select(trash).await?;
        let there: Vec<u32> = search::uid_search(s, format!("X-GM-MSGID {gm}")).await?.into_iter().collect();
        mark_and_expunge(s, &there, uidplus).await
    }

    /// Search the inbox for a text (imap searches one folder at a time). With
    /// `operators` the text is the search box with from:, is:, in: and so on.
    pub async fn search(&mut self, text: &str, top: u32, operators: bool) -> Result<Value> {
        let (folder, keys) = if operators {
            let c = crate::criteria::criteria(&Query::parse(text, crate::criteria::today()));
            (c.folder, c.keys)
        } else {
            let clean: String = text
                .chars()
                .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
                .take(200)
                .collect();
            // like criteria.rs: non ascii text needs the charset, else "josé" finds nothing
            // or the server answers BADCHARSET
            let keys = if clean.is_ascii() {
                format!("TEXT \"{clean}\"")
            } else {
                format!("CHARSET UTF-8 TEXT \"{clean}\"")
            };
            (None, keys)
        };
        let name = match folder {
            Some(f) => self.mailbox_named(&f).await?,
            None => self.mailbox("inbox").await?,
        };
        let folder_id = ids::folder_id(&name);
        let s = self.session().await?;
        let mb = s.select(&name).await?;
        let validity = mb.uid_validity.unwrap_or(0);
        let found = search::uid_search(s, keys).await?;
        let mut uids: Vec<u32> = found.into_iter().collect();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.truncate(top as usize);
        if uids.is_empty() {
            return Ok(json!({"value": []}));
        }
        let set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let fetched: Vec<_> = s.uid_fetch(set, LIST_PART).await?.try_collect().await?;
        let value: Vec<Value> = fetched
            .iter()
            .filter_map(|f| {
                let uid = f.uid?;
                let fl = flags_of(f);
                let ts = f.internal_date().map(|d| d.timestamp()).unwrap_or(0);
                let mut raw = f.header().unwrap_or_default().to_vec();
                raw.extend_from_slice(f.text().unwrap_or_default());
                let id = ids::message_id(&MsgRef {
                    mailbox: name.clone(),
                    validity,
                    uid,
                });
                Some(convert::summary(&id, &folder_id, &raw, &fl, ts, f.size))
            })
            .collect();
        Ok(json!({ "value": value }))
    }
}

/// The flags of a fetched mail for the list, with its categories out of the keywords.
fn flags_of(f: &async_imap::types::Fetch) -> Flags {
    use async_imap::types::Flag;
    let has = |want: Flag<'_>| f.flags().any(|x| x == want);
    let custom = keywords::custom_flags(f.flags());
    Flags {
        seen: has(Flag::Seen),
        flagged: has(Flag::Flagged),
        draft: has(Flag::Draft),
        answered: has(Flag::Answered),
        forwarded: custom.iter().any(|k| k.eq_ignore_ascii_case("$Forwarded")),
        categories: keywords::categories(custom.iter().map(String::as_str)),
    }
}

async fn mark_and_expunge(s: &mut crate::conn::Session, uids: &[u32], uidplus: bool) -> Result<()> {
    if uids.is_empty() {
        return Ok(());
    }
    let _: Vec<_> = s
        .uid_store(uid_set(uids), "+FLAGS.SILENT (\\Deleted)")
        .await?
        .try_collect()
        .await?;
    expunge_these(s, uids, uidplus).await
}

fn uid_set(uids: &[u32]) -> String {
    uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

/// Takes only the mails `uids` out of the open folder for good. A plain EXPUNGE takes every
/// mail marked deleted, also the ones an other program marked: with UIDPLUS only this
/// ones go, without it only when no other mail there is marked.
async fn expunge_these(s: &mut crate::conn::Session, uids: &[u32], uidplus: bool) -> Result<()> {
    if uidplus {
        let _: Vec<_> = s.uid_expunge(uid_set(uids)).await?.try_collect().await?;
        return Ok(());
    }
    if others_marked(s, uids).await? {
        return Err(Never(OTHERS_MARKED.into()).into());
    }
    let _: Vec<_> = s.expunge().await?.try_collect().await?;
    Ok(())
}

const OTHERS_MARKED: &str = "an other mail program marked mails in this folder as deleted, and \
     this server can not take out just one mail, so nothing was taken out";

/// another mail then `uids` in the open folder is marked deleted
async fn others_marked(s: &mut crate::conn::Session, uids: &[u32]) -> Result<bool> {
    let marked = search::uid_search(s, "DELETED").await?;
    Ok(marked.iter().any(|u| !uids.contains(u)))
}

/// A name for a new folder: not empty, not to long, no control chars and no * or %
/// (the wildcards of LIST, a folder with them can not be listed alone anymore).
fn folder_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 200
        && !name.chars().any(|c| c.is_control() || c == '*' || c == '%')
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_folder_tree_counts_children_once() {
        use super::{Folder, Tree};
        let f = |name: &str| Folder { name: name.into(), delimiter: Some("/".into()), role: None };
        let all = [f("A"), f("A/b"), f("A/c"), f("A/b/d"), f("X/y")];
        let tree = Tree::of(&all);
        assert_eq!((tree.children("A"), tree.children("A/b"), tree.children("A/c")), (2, 1, 0));
        assert_eq!(tree.parent(&all[3]), Some("A/b"));
        // X itself is not in the list, then y stands at the top
        assert_eq!(tree.parent(&all[4]), None);
    }

    #[test]
    fn folder_names_without_wildcards_or_control_chars() {
        use super::folder_name_ok;
        assert!(folder_name_ok("Imported"));
        assert!(folder_name_ok("Local Folders [2]"));
        assert!(!folder_name_ok(""));
        assert!(!folder_name_ok("a*b"));
        assert!(!folder_name_ok("100%"));
        assert!(!folder_name_ok("a\nb"));
        assert!(!folder_name_ok("a\u{7f}"));
        assert!(!folder_name_ok(&"x".repeat(201)));
    }

    use super::*;

    #[tokio::test]
    async fn the_last_mail_is_shared_and_goes_away() {
        let long = std::time::Duration::from_secs(60);
        let kept = LastRaw::new(long, 10);
        kept.put("a", b"0123456789".to_vec().into());
        // each file of the mail comes out of the same bytes
        assert_eq!(kept.get("a").as_deref().map(Vec::as_slice), Some(&b"0123456789"[..]));
        assert_eq!(kept.get("a").as_deref().map(Vec::as_slice), Some(&b"0123456789"[..]));
        assert!(kept.get("b").is_none());
        kept.clear();
        kept.put("b", b"0123456789x".to_vec().into());
        assert!(kept.get("b").is_none(), "over the max");

        let short = LastRaw::new(std::time::Duration::from_millis(5), 10);
        short.put("a", b"x".to_vec().into());
        for _ in 0..200 {
            if short.slot.lock().unwrap().is_none() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the mail stayed in memory");
    }

    #[test]
    fn roles_from_attributes_or_names() {
        assert_eq!(role_of("INBOX", &[]), Some("inbox"));
        assert_eq!(
            role_of("[Gmail]/Sent Mail", &["sent".into()]),
            Some("sentitems")
        );
        assert_eq!(role_of("INBOX.Sent", &[]), Some("sentitems"));
        assert_eq!(role_of("Spam", &[]), Some("junkemail"));
        assert_eq!(role_of("Werk", &[]), None);
    }
}
