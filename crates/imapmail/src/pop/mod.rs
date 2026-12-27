// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A pop3 account: the server is only a drop box. New mails come into the local
//! mailbox (Inbox), every other folder is local only, like the pop accounts of
//! outlook. Sending goes over smtp like an imap account. The requests of the mail code
//! are answered from the local mailbox, so the rest of the app works the same.

pub mod client;
pub mod fetch;
pub mod local;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use outlook_core::SessionState;
use outlook_core::clock::unix_now as now;
use serde_json::{Value, json};
use session::{CommandReceiver, SessionEvent};
use tokio::net::TcpStream;
use tokio::sync::mpsc::UnboundedSender;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;

use crate::filter::ListFilter;
use crate::auth::{Auth, Login};
use crate::backend::Backend;
use crate::conn::Account;
use crate::convert::{self, Flags};
use crate::ids::{self, MsgRef};
pub use fetch::Leave;
use local::{FOLDERS, Local, Row};

const POP3S_PORT: u16 = 995;
const CONNECT_WAIT: Duration = Duration::from_secs(20);
/// the server is asked for new mail at most this often
const FETCH_EVERY: Duration = Duration::from_secs(60);
/// the mailbox part of our mail ids: one name, a mail keeps its id when it moves
const ID_BOX: &str = "pop";

/// What the app gives to start a pop account. `account.imap_host`/`imap_port` are the
/// pop3 server here, smtp is the same as for imap.
pub struct PopConfig {
    pub account: Account,
    pub leave: Leave,
    /// the encrypted local mailbox (accounts/<id>/pop.db)
    pub mailbox: PathBuf,
    pub key_hex: String,
}

fn tls() -> Result<TlsConnector> {
    use rustls_platform_verifier::ConfigVerifierExt as _;
    let config = ClientConfig::with_platform_verifier().context("no system certificates")?;
    Ok(TlsConnector::from(Arc::new(config)))
}

type PopClient = client::Client<TlsStream<TcpStream>>;

/// TLS from the first byte on 995, STLS on any other port (110). No plain login ever.
async fn connect(a: &Account, login: &Login) -> Result<PopClient> {
    a.check()?;
    let Login::Password(password) = login else {
        bail!("this pop3 account signs in with a password only");
    };
    let tcp = tokio::time::timeout(CONNECT_WAIT, netproxy::connect_tcp(a.imap_host.as_str(), a.imap_port))
        .await
        .context("the pop3 server did not answer in time")?
        .with_context(|| format!("cannot reach {}", a.imap_host))?;
    let name = ServerName::try_from(a.imap_host.clone()).context("bad server name")?;
    let tcp = if a.imap_port == POP3S_PORT {
        tcp
    } else {
        client::Client::greet(tcp).await?.stls().await?
    };
    let stream = tokio::time::timeout(CONNECT_WAIT, tls()?.connect(name, tcp))
        .await
        .context("the secure connection took too long")?
        .context("the secure connection failed (certificate?)")?;
    let mut c = if a.imap_port == POP3S_PORT {
        client::Client::greet(stream).await?
    } else {
        client::Client::new(stream)
    };
    c.login(&a.username, password).await?;
    Ok(c)
}

/// Sign in and quit, for the test of a new account (see crate::check_login)
pub(crate) async fn check_login(a: &Account, login: &Login) -> Result<()> {
    let mut c = connect(a, login).await?;
    let _ = tokio::time::timeout(CONNECT_WAIT, c.quit()).await;
    Ok(())
}

pub struct Pop {
    account: Account,
    auth: Auth,
    leave: Leave,
    local: Local,
    events: Option<UnboundedSender<SessionEvent>>,
    last_fetch: Option<Instant>,
    failing: bool,
}

pub fn mail_id(id: i64) -> String {
    let uid = u32::try_from(id).unwrap_or(0);
    ids::message_id(&MsgRef {
        mailbox: ID_BOX.into(),
        validity: 1,
        uid,
    })
}

fn local_id(id: &str) -> Result<i64> {
    let r = ids::parse_message_id(id).context("not a mail of this account")?;
    if r.mailbox != ID_BOX {
        bail!("not a mail of this account");
    }
    Ok(i64::from(r.uid))
}

/// A folder id or well-known name to the role of a local folder.
fn role_of(id: &str) -> Result<&'static str> {
    let name = ids::mailbox_of(id).unwrap_or_else(|| id.to_ascii_lowercase());
    FOLDERS
        .iter()
        .find(|(r, _)| *r == name)
        .map(|(r, _)| *r)
        .with_context(|| format!("this account has no {name} folder"))
}

fn row_json(r: &Row) -> Value {
    let fl = Flags {
        seen: r.seen,
        flagged: r.flagged,
        draft: r.folder == "drafts",
        answered: r.answered,
        forwarded: false,
        categories: r.categories.clone(),
    };
    let mut v = convert::summary(&mail_id(r.id), &ids::folder_id(&r.folder), &r.head, &fl, r.received, Some(r.size));
    // `received` is the Date here, no good for the rules
    v["ArrivedAt"] = r.arrived.into();
    v
}

/// A page of the mails that fit a filter.
fn filtered(local: &Local, role: &str, f: &ListFilter, top: u32, skip: u32) -> Result<Value> {
    const AT_ONCE: u32 = 500;
    let want = skip.saturating_add(top) as usize;
    let mut fit = Vec::new();
    let mut from = 0;
    while fit.len() < want {
        let rows = local.list_by_date(role, AT_ONCE, from)?;
        fit.extend(rows.iter().map(row_json).filter(|m| f.matches(m)));
        if rows.len() < AT_ONCE as usize {
            break;
        }
        from += AT_ONCE;
    }
    let page: Vec<Value> = fit.into_iter().skip(skip as usize).take(top as usize).collect();
    Ok(json!({ "value": page }))
}

impl Pop {
    pub fn new(account: Account, auth: Auth, leave: Leave, local: Local) -> Self {
        Self {
            account,
            auth,
            leave,
            local,
            events: None,
            last_fetch: None,
            failing: false,
        }
    }

    /// Ask the server for new mail now (one round).
    pub async fn fetch_now(&mut self) -> Result<fetch::Report> {
        self.last_fetch = Some(Instant::now());
        let login = self.auth.login().await?;
        let mut c = connect(&self.account, &login).await?;
        fetch::round(&mut c, &mut self.local, &self.leave, now()).await
    }

    /// A round when the last one is long enough ago. A failure shows in the status,
    /// the mails here are still there.
    async fn fetch_if_due(&mut self) {
        if self.last_fetch.is_some_and(|t| t.elapsed() < FETCH_EVERY) {
            return;
        }
        match self.fetch_now().await {
            Ok(rep) => {
                if rep.fetched > 0 || rep.removed > 0 {
                    tracing::info!("pop: {} new, {} removed from the server", rep.fetched, rep.removed);
                }
                if rep.more {
                    // the rest right at the next request
                    self.last_fetch = None;
                }
                if self.failing {
                    self.failing = false;
                    self.state(SessionState::Ready { hosts: Vec::new() });
                }
            }
            Err(e) => {
                let text = format!("{e:#}");
                tracing::warn!("pop {}: {text}", self.account.imap_host);
                self.failing = true;
                self.state(SessionState::Failed(text));
            }
        }
    }

    fn state(&self, s: SessionState) {
        if let Some(ev) = &self.events {
            let _ = ev.send(SessionEvent::State(s));
        }
    }

    fn row(&self, id: &str) -> Result<Row> {
        self.local.get(local_id(id)?)?.context("that mail is not here anymore")
    }
}

impl Backend for Pop {
    fn account(&self) -> &Account {
        &self.account
    }
    fn auth(&self) -> &Auth {
        &self.auth
    }
    fn me(&self) -> Value {
        json!({"DisplayName": self.account.name, "EmailAddress": self.account.address})
    }
    fn reset(&mut self) {}
    async fn raw(&mut self, id: &str) -> Result<std::sync::Arc<Vec<u8>>> {
        self.local
            .raw(local_id(id)?)?
            .map(std::sync::Arc::new)
            .context("that mail is not here anymore")
    }
    async fn message(&mut self, id: &str) -> Result<Value> {
        let raw = self.raw(id).await?;
        let mut v = convert::full(id, &raw).context("the mail could not be read")?;
        if let (Some(m), Ok(r)) = (v.as_object_mut(), self.row(id)) {
            m.insert("ParentFolderId".into(), json!(ids::folder_id(&r.folder)));
            m.insert("IsRead".into(), json!(r.seen));
            m.insert("Categories".into(), json!(r.categories));
        }
        Ok(v)
    }
    async fn keep_sent(&mut self, bytes: &[u8]) -> Result<()> {
        self.local.add("sentitems", bytes, now(), true).map(|_| ())
    }
    async fn import(&mut self, folder: &str, bytes: &[u8], seen: bool, flagged: bool) -> Result<()> {
        let role = role_of(folder)?;
        let when = crate::convert::mail_date(bytes).unwrap_or_else(now);
        let id = self.local.add(role, bytes, when, seen)?;
        if flagged {
            self.local.set_flags(id, None, Some(true), None)?;
        }
        Ok(())
    }
    async fn mark_answered(&mut self, id: &str) -> Result<()> {
        self.local.set_flags(local_id(id)?, None, None, Some(true))
    }
    async fn save_draft(&mut self, token: &str, bytes: &[u8]) -> Result<()> {
        self.local.save_draft(token, bytes, now())
    }
    async fn drop_draft(&mut self, token: &str) -> Result<()> {
        self.local.drop_draft(token)
    }
    async fn remove_message(&mut self, id: &str) -> Result<()> {
        self.local.remove(local_id(id)?)
    }
    async fn in_drafts(&mut self, id: &str) -> bool {
        self.row(id).is_ok_and(|r| r.folder == "drafts")
    }
    async fn quota(&mut self) -> Result<Value> {
        Ok(crate::quota::answer(Some((self.local.total_size()?, None))))
    }
    async fn folders(&mut self, parent: Option<&str>) -> Result<Value> {
        if parent.is_some() {
            return Ok(json!({"value": []}));
        }
        self.fetch_if_due().await;
        let mut value = Vec::new();
        for (role, name) in FOLDERS {
            let (unread, total) = self.local.counts(role)?;
            value.push(json!({
                "Id": ids::folder_id(role),
                "DisplayName": name,
                "UnreadItemCount": unread,
                "TotalItemCount": total,
                "ChildFolderCount": 0,
            }));
        }
        Ok(json!({ "value": value }))
    }
    async fn folder(&mut self, id: &str) -> Result<Value> {
        let role = role_of(id)?;
        let (unread, total) = self.local.counts(role)?;
        Ok(json!({"Id": ids::folder_id(role), "UnreadItemCount": unread, "TotalItemCount": total}))
    }
    async fn messages(
        &mut self,
        folder: &str,
        filter: Option<&ListFilter>,
        top: u32,
        skip: u32,
    ) -> Result<Value> {
        let role = role_of(folder)?;
        if role == "inbox" && skip == 0 {
            self.fetch_if_due().await;
        }
        if let Some(f) = filter {
            return filtered(&self.local, role, f, top, skip);
        }
        let rows = self.local.list(role, top, skip)?;
        let value: Vec<Value> = rows.iter().map(row_json).collect();
        if skip > 0 {
            return Ok(json!({ "value": value }));
        }
        let all: Vec<String> = self.local.ids(role)?.into_iter().map(mail_id).collect();
        Ok(json!({"value": value, (ids::ALL_IDS): all}))
    }
    async fn search(&mut self, text: &str, top: u32, operators: bool) -> Result<Value> {
        let mut folder = None;
        let mut words = Vec::new();
        let mut cats = Vec::new();
        for w in search_tokens(text).into_iter().take(20) {
            if operators && let Some((k, v)) = w.split_once(':') {
                // -category:x is a NOT, the leading minus is no part of the name
                let (k, not) = match k.strip_prefix('-') {
                    Some(k) => (k, true),
                    None => (k, false),
                };
                if k.eq_ignore_ascii_case("in") {
                    folder = Some(match v.to_ascii_lowercase().as_str() {
                        "sent" => "sentitems",
                        "trash" | "deleted" => "deleteditems",
                        "junk" | "spam" => "junkemail",
                        "drafts" => "drafts",
                        _ => "inbox",
                    });
                }
                // a category is no word of the text, it is in its own column
                if k.eq_ignore_ascii_case("category") {
                    if !v.is_empty() {
                        cats.push((v.to_owned(), !not));
                    }
                    continue;
                }
                // other operators: the word after it is still a good search word
                if !v.is_empty() && !k.eq_ignore_ascii_case("in") && !k.eq_ignore_ascii_case("is") {
                    words.push(v.to_lowercase());
                }
                continue;
            }
            if !w.is_empty() {
                words.push(w.to_lowercase());
            }
        }
        let rows = self.local.search(folder, &words, &cats, top)?;
        Ok(json!({"value": rows.iter().map(row_json).collect::<Vec<_>>()}))
    }
    async fn patch(&mut self, id: &str, body: &Value) -> Result<()> {
        let seen = body.get("IsRead").and_then(Value::as_bool);
        let flagged = body
            .pointer("/Flag/FlagStatus")
            .and_then(Value::as_str)
            .map(|s| s.eq_ignore_ascii_case("flagged"));
        let id = local_id(id)?;
        // checked before anything changes
        let cats = crate::keywords::wanted(body)?;
        self.local.set_flags(id, seen, flagged, None)?;
        if let Some(cats) = cats {
            self.local.set_categories(id, &cats)?;
        }
        Ok(())
    }
    async fn categories_in_use(&mut self) -> Result<Vec<String>> {
        self.local.categories_in_use()
    }
    async fn move_to(&mut self, id: &str, dest: &str) -> Result<()> {
        self.local.move_to(local_id(id)?, role_of(dest)?)
    }
    /// Gone for good, from any folder (a normal delete comes in as a move).
    async fn delete(&mut self, id: &str) -> Result<()> {
        // not here anymore is fine too, a error made the app try it for ever
        self.local.remove(local_id(id)?)
    }
}

/// The session of a pop3 account: open the mailbox, a first round to show the login
/// works, then answer requests until every handle is gone.
pub async fn run(
    cfg: PopConfig,
    auth: Auth,
    events: UnboundedSender<SessionEvent>,
    commands: CommandReceiver,
) -> Result<()> {
    let _ = events.send(SessionEvent::State(SessionState::Starting));
    let local = match Local::open(&cfg.mailbox, &cfg.key_hex) {
        Ok(l) => l,
        Err(e) => {
            let text = format!("{e:#}");
            let _ = events.send(SessionEvent::State(SessionState::Failed(text)));
            return Err(e);
        }
    };
    let mut pop = Pop::new(cfg.account, auth, cfg.leave, local);
    pop.events = Some(events.clone());
    match pop.fetch_now().await {
        Ok(rep) => {
            tracing::info!("pop {} signed in, {} new", pop.account.imap_host, rep.fetched);
            if rep.more {
                pop.last_fetch = None;
            }
            let _ = events.send(SessionEvent::State(SessionState::Ready { hosts: Vec::new() }));
        }
        Err(e) => {
            let text = format!("{e:#}");
            tracing::warn!("pop {}: {text}", pop.account.imap_host);
            pop.failing = true;
            let _ = events.send(SessionEvent::State(SessionState::Failed(text)));
        }
    }
    crate::serve(&mut pop, commands).await
}

/// the words of a search, a "quoted part" stays one word so category:"To Do" works.
/// control chars and the quotes themself are dropped
fn search_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if c.is_whitespace() && !quoted {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else if !c.is_control() {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod token_tests {
    use super::search_tokens;

    #[test]
    fn quotes_keep_a_name_together() {
        assert_eq!(search_tokens(r#"hi category:"To Do"  -category:red"#), ["hi", "category:To Do", "-category:red"]);
        assert_eq!(search_tokens("a\u{7}b \"open"), ["ab", "open"]);
        assert!(search_tokens("   ").is_empty());
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn a_filter_goes_over_every_page() {
        let mut l = Local::in_memory().unwrap();
        for i in 0..620i64 {
            let who = if i % 300 == 0 { "ann@x.org" } else { "joann@x.org" };
            let m = format!("From: {who}\r\nTo: me@y.org\r\nSubject: {i}\r\n\r\ntext\r\n");
            l.add("inbox", m.as_bytes(), 1_800_000_000 + i, i != 5).unwrap();
        }
        let subjects = |f: &str, top, skip| -> Vec<String> {
            let f = ListFilter::parse(f).unwrap();
            let v = filtered(&l, "inbox", &f, top, skip).unwrap();
            v["value"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["Subject"].as_str().unwrap().to_owned())
                .collect()
        };
        let ann = "From/EmailAddress/Address eq 'ann@x.org'";
        assert_eq!(subjects(ann, 100, 0), ["600", "300", "0"]);
        assert_eq!(subjects(ann, 1, 1), ["300"]);
        assert_eq!(subjects("IsRead eq false", 100, 0), ["5"]);
        assert!(subjects(ann, 100, 3).is_empty());
    }
}
