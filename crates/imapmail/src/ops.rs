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
use crate::ids::{self, MsgRef};
use crate::keywords;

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
    last_raw: Option<(String, std::time::Instant, Vec<u8>)>,
}

/// how long the last mail is kept, and up to what size
const RAW_KEEP: std::time::Duration = std::time::Duration::from_secs(120);
const RAW_KEEP_MAX: usize = 40 * 1024 * 1024;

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

impl Imap {
    pub fn new(account: Account, auth: Auth) -> Self {
        Self {
            account,
            auth,
            session: None,
            gmail: None,
            caps: None,
            folders: None,
            last_raw: None,
        }
    }

    async fn session(&mut self) -> Result<&mut Session> {
        if self.session.is_none() {
            let login = self.auth.login().await?;
            match connect(&self.account, &login).await {
                Ok(s) => self.session = Some(s),
                Err(e) => {
                    // a refused token: the next try asks google a fresh one
                    self.auth.forget_token().await;
                    return Err(e);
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

    fn parent_of(f: &Folder, all: &[Folder]) -> Option<String> {
        let d = f.delimiter.as_deref()?;
        let (parent, _) = f.name.rsplit_once(d)?;
        all.iter()
            .any(|x| x.name == parent)
            .then(|| parent.to_owned())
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

    async fn folder_json(&mut self, f: &Folder, all: &[Folder]) -> Value {
        let children = all
            .iter()
            .filter(|x| Self::parent_of(x, all).as_deref() == Some(f.name.as_str()))
            .count();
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
        let mut value = Vec::new();
        for f in all
            .iter()
            .filter(|f| Self::parent_of(f, &all) == parent_name)
        {
            value.push(self.folder_json(f, &all).await);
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
            .with_context(|| format!("this account has no {wanted} folder"))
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
    pub async fn messages(&mut self, folder: &str, top: u32, skip: u32) -> Result<Value> {
        let name = self.mailbox(folder).await?;
        let folder_id = ids::folder_id(&name);
        let s = self.session().await?;
        let mb = s.select(&name).await?;
        let validity = mb.uid_validity.unwrap_or(0);
        let last = mb.exists.saturating_sub(skip);
        if last == 0 {
            return Ok(json!({"value": []}));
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
        Ok(json!({"value": rows.into_iter().map(|(_, v)| v).collect::<Vec<_>>()}))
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
    pub async fn raw(&mut self, id: &str) -> Result<Vec<u8>> {
        if let Some((kept, at, bytes)) = &self.last_raw
            && kept == id
            && at.elapsed() < RAW_KEEP
        {
            return Ok(bytes.clone());
        }
        let bytes = self.fetch_raw(id, None).await?;
        self.last_raw = (bytes.len() <= RAW_KEEP_MAX)
            .then(|| (id.to_owned(), std::time::Instant::now(), bytes.clone()));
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
        if !uidplus && others_marked(s, r.uid).await? {
            anyhow::bail!(OTHERS_MARKED);
        }
        s.uid_copy(r.uid.to_string(), &target).await?;
        let _: Vec<_> = s
            .uid_store(r.uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
            .await?
            .try_collect()
            .await?;
        expunge_one(s, r.uid, uidplus).await
    }

    /// Like outlook: to Deleted Items, and gone for good when it is there already.
    pub async fn delete(&mut self, id: &str) -> Result<()> {
        let trash = self.mailbox("deleteditems").await.ok();
        let r = ids::parse_message_id(id).context("not a mail of this account")?;
        match trash {
            Some(t) if t != r.mailbox => self.move_to(id, &ids::folder_id(&t)).await,
            _ => {
                let uidplus = self.has("UIDPLUS").await;
                let (r, s) = self.open(id).await?;
                let _: Vec<_> = s
                    .uid_store(r.uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
                    .await?
                    .try_collect()
                    .await?;
                expunge_one(s, r.uid, uidplus).await
            }
        }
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
        let found = s.uid_search(keys).await?;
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

/// Takes only the mail `uid` out of the open folder for good. A plain EXPUNGE takes every
/// mail marked deleted, also the ones an other program marked: with UIDPLUS only this
/// uid goes, without it only when no other mail there is marked.
async fn expunge_one(s: &mut crate::conn::Session, uid: u32, uidplus: bool) -> Result<()> {
    if uidplus {
        let _: Vec<_> = s.uid_expunge(uid.to_string()).await?.try_collect().await?;
        return Ok(());
    }
    if others_marked(s, uid).await? {
        anyhow::bail!(OTHERS_MARKED);
    }
    let _: Vec<_> = s.expunge().await?.try_collect().await?;
    Ok(())
}

const OTHERS_MARKED: &str = "an other mail program marked mails in this folder as deleted, and \
     this server can not take out just one mail, so nothing was taken out";

/// another mail then `uid` in the open folder is marked deleted
async fn others_marked(s: &mut crate::conn::Session, uid: u32) -> Result<bool> {
    let marked = s.uid_search("DELETED").await?;
    Ok(marked.iter().any(|u| *u != uid))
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
