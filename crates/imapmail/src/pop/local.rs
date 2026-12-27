// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The local mailbox of a pop3 account. For pop the mails exist only here, so this is
//! no cache: an encrypted sqlite file next to the cache (same key) that nothing ever
//! prunes. Folders are fixed: Inbox, Sent, Drafts, Deleted Items, Junk.

use std::path::Path;

use anyhow::{Context as _, Result, bail};
use rusqlite::{Connection, OptionalExtension as _, params};

/// (role, name shown) of the folders a pop account has
pub const FOLDERS: [(&str, &str); 5] = [
    ("inbox", "Inbox"),
    ("sentitems", "Sent Items"),
    ("drafts", "Drafts"),
    ("deleteditems", "Deleted Items"),
    ("junkemail", "Junk Email"),
];

/// the start of the text kept next to the header, for the preview in the list
const HEAD_TEXT: usize = 2048;
/// how much of a mail goes in the search column
const SEARCH_TEXT: usize = 16 * 1024;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mails (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    folder TEXT NOT NULL,
    received INTEGER NOT NULL,
    size INTEGER NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0,
    flagged INTEGER NOT NULL DEFAULT 0,
    answered INTEGER NOT NULL DEFAULT 0,
    draft_token TEXT,
    head BLOB NOT NULL,
    search TEXT NOT NULL,
    raw BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS mails_folder ON mails(folder, received);
CREATE TABLE IF NOT EXISTS old_uidls (
    uidl TEXT PRIMARY KEY,
    arrived INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS uidls (
    uidl TEXT PRIMARY KEY,
    fetched INTEGER NOT NULL,
    mail INTEGER
);
";

/// `arrived` of mail that was on the server before the account was here: known, and older
/// then any time the rules start from. Not 0, its Date can be missing or in the future
pub const ALREADY_THERE: i64 = 1;

/// The order of the list. New mail is on top by the time it came in, with a old Date it
/// would else stay under the page that is synced. The index has the same text, so sqlite
/// does not read every mail for it
const CAME_IN: &str = "CASE WHEN arrived > 1 THEN arrived ELSE received END";

/// One mail row for the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub folder: String,
    pub received: i64,
    pub size: u32,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub head: Vec<u8>,
    /// the categories, kept only here (pop has no flags on the server)
    pub categories: Vec<String>,
    /// when it was fetched. ALREADY_THERE for mail from before the account was here, 0
    /// when not known (then the Date counts)
    pub arrived: i64,
}

/// A uidl we have, and when it came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub fetched: i64,
    /// the local mail, None when it was not taken (too big)
    pub mail: Option<i64>,
    /// that local mail is deleted for good (out of Deleted Items too)
    pub gone: bool,
}

pub struct Local {
    conn: Connection,
}

pub fn is_folder(role: &str) -> bool {
    FOLDERS.iter().any(|(r, _)| *r == role)
}

/// header + the first bytes of the text, what the list needs to show a row
fn head_of(raw: &[u8]) -> Vec<u8> {
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
        .or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 2))
        .unwrap_or(raw.len());
    let text_end = (end + HEAD_TEXT).min(raw.len());
    raw[..text_end].to_vec()
}

/// lower case subject, people and the start of the text, for the search
fn search_of(raw: &[u8]) -> String {
    let Some(m) = mail_parser::MessageParser::default().parse(raw) else {
        return String::new();
    };
    let mut s = String::new();
    s.push_str(m.subject().unwrap_or_default());
    for list in [m.from(), m.to(), m.cc()].into_iter().flatten() {
        for a in list.mailboxes() {
            s.push(' ');
            s.push_str(a.name().unwrap_or_default());
            s.push(' ');
            s.push_str(a.address().unwrap_or_default());
        }
    }
    s.push(' ');
    let text = m.body_text(0).unwrap_or_default();
    s.extend(text.chars().take(SEARCH_TEXT));
    s.to_lowercase()
}

/// the categories column (names with a line break between) as a list
fn split_categories(s: &str) -> Vec<String> {
    s.split('\n')
        .filter(|c| !c.is_empty())
        .take(crate::keywords::MAX_CATEGORIES)
        .map(str::to_owned)
        .collect()
}

impl Local {
    /// The encrypted mailbox (sqlcipher, raw 32 byte key as 64 hex). Unlike the cache a
    /// file that does not open is never removed: it holds the only copy of the mails.
    pub fn open(path: &Path, key_hex: &str) -> Result<Self> {
        if key_hex.len() != 64 || !key_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("the mailbox key must be 64 hex chars");
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).context("the local mailbox can not be opened")?;
        // hex only (checked above), so it can not break out of the pragma
        conn.execute_batch(&format!("PRAGMA key = \"x'{key_hex}'\";"))?;
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
            .context("the local mailbox does not open with this key")?;
        Self::init(conn)
    }

    /// plain and in memory, for the tests
    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        conn.execute_batch(SCHEMA)?;
        // a mailbox of a older version has no categories column yet
        let has: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('mails') WHERE name = 'categories'",
            [],
            |r| r.get(0),
        )?;
        if has == 0 {
            conn.execute_batch("ALTER TABLE mails ADD COLUMN categories TEXT NOT NULL DEFAULT ''")?;
        }
        let has: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('mails') WHERE name = 'arrived'",
            [],
            |r| r.get(0),
        )?;
        if has == 0 {
            // a mailbox that is in use already had its first fetch. Before the column, so
            // when this stops half way it is done again
            let used: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM mails) OR EXISTS (SELECT 1 FROM uidls)", [], |r| r.get(0))?;
            conn.pragma_update(None, "user_version", i64::from(used))?;
            conn.execute_batch("ALTER TABLE mails ADD COLUMN arrived INTEGER NOT NULL DEFAULT 0")?;
        }
        conn.execute_batch(&format!("CREATE INDEX IF NOT EXISTS mails_came_in ON mails(folder, {CAME_IN})"))?;
        Ok(Self { conn })
    }

    /// A new mail in a folder, its id back.
    pub fn add(&mut self, folder: &str, raw: &[u8], received: i64, seen: bool) -> Result<i64> {
        if !is_folder(folder) {
            bail!("no such folder");
        }
        self.conn.execute(
            "INSERT INTO mails (folder, received, size, seen, head, search, raw)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                folder,
                received,
                raw.len() as i64,
                seen,
                head_of(raw),
                search_of(raw),
                raw
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Was the mail that is on the server at the start written down already?
    pub fn started(&self) -> Result<bool> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? > 0)
    }

    /// These mails are on the server now and are no new mail, `arrived` is what they get
    /// when they are fetched. Kept in the file, a big mailbox takes many rounds and what
    /// comes in between is new. One that was noted before keeps what it had.
    pub fn note_old(&mut self, uidls: &[(u32, String)], arrived: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare("INSERT OR IGNORE INTO old_uidls (uidl, arrived) VALUES (?1, ?2)")?;
            for (_, u) in uidls {
                st.execute(params![u, arrived])?;
            }
        }
        tx.pragma_update(None, "user_version", 1)?;
        tx.commit()?;
        Ok(())
    }

    /// A mail from the server and its uidl in one go: both or nothing. It came in
    /// now, only what was noted as old did not.
    pub fn add_fetched(&mut self, uidl: &str, raw: &[u8], now: i64) -> Result<i64> {
        let received = mail_parser::MessageParser::default()
            .parse_headers(raw)
            .and_then(|m| m.date().map(|d| d.to_timestamp()))
            .filter(|t| *t > 0 && *t <= now + 86_400)
            .unwrap_or(now);
        let tx = self.conn.transaction()?;
        let old: Option<i64> = tx
            .query_row("SELECT arrived FROM old_uidls WHERE uidl = ?1", params![uidl], |r| r.get(0))
            .optional()?;
        tx.execute("DELETE FROM old_uidls WHERE uidl = ?1", params![uidl])?;
        tx.execute(
            "INSERT INTO mails (folder, received, size, seen, head, search, raw, arrived)
             VALUES ('inbox', ?1, ?2, 0, ?3, ?4, ?5, ?6)",
            params![
                received,
                raw.len() as i64,
                head_of(raw),
                search_of(raw),
                raw,
                old.unwrap_or(now)
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT OR REPLACE INTO uidls (uidl, fetched, mail) VALUES (?1, ?2, ?3)",
            params![uidl, now, id],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// a uidl that was looked at but not taken (too big), so it is not tried again
    pub fn skip_uidl(&mut self, uidl: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO uidls (uidl, fetched, mail) VALUES (?1, ?2, NULL)",
            params![uidl, now],
        )?;
        Ok(())
    }

    pub fn known(&self, uidl: &str) -> Result<Option<Known>> {
        Ok(self
            .conn
            .query_row(
                "SELECT u.fetched, u.mail, u.mail IS NOT NULL AND m.id IS NULL
                 FROM uidls u LEFT JOIN mails m ON m.id = u.mail WHERE u.uidl = ?1",
                params![uidl],
                |r| {
                    Ok(Known {
                        fetched: r.get(0)?,
                        mail: r.get(1)?,
                        gone: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// The uidls that are no longer on the server are forgotten (the server removed
    /// them, by us or by an other program).
    pub fn forget_uidls(&mut self, gone: &[String]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for u in gone {
            tx.execute("DELETE FROM uidls WHERE uidl = ?1", params![u])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn uidls(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT uidl FROM uidls")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
        Ok(Row {
            id: r.get(0)?,
            folder: r.get(1)?,
            received: r.get(2)?,
            size: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(u32::MAX),
            seen: r.get(4)?,
            flagged: r.get(5)?,
            answered: r.get(6)?,
            head: r.get(7)?,
            categories: split_categories(&r.get::<_, String>(8)?),
            arrived: r.get(9)?,
        })
    }

    const COLS: &'static str = "id, folder, received, size, seen, flagged, answered, head, categories, arrived";

    /// The newest mails of a folder by the time they came in, newest first.
    pub fn list(&self, folder: &str, top: u32, skip: u32) -> Result<Vec<Row>> {
        self.list_by(CAME_IN, folder, top, skip)
    }

    /// The same by Date, for a list that is cut on the date (older mail).
    /// Every mail of a folder.
    pub fn ids(&self, folder: &str) -> Result<Vec<i64>> {
        let mut st = self.conn.prepare("SELECT id FROM mails WHERE folder = ?1")?;
        let rows = st.query_map([folder], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn list_by_date(&self, folder: &str, top: u32, skip: u32) -> Result<Vec<Row>> {
        self.list_by("received", folder, top, skip)
    }

    /// `order` is one of the fixed texts above, never input
    fn list_by(&self, order: &'static str, folder: &str, top: u32, skip: u32) -> Result<Vec<Row>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {} FROM mails WHERE folder = ?1 ORDER BY {order} DESC, id DESC LIMIT ?2 OFFSET ?3",
            Self::COLS
        ))?;
        let rows = st.query_map(params![folder, top, skip], Self::row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Mails with all these words (case blind), in one folder or all, newest first.
    /// `cats` are categories the mail must have (case blind, ascii).
    /// `cats` are (name, wanted): false means the mail may NOT have it (-category:x)
    pub fn search(
        &self,
        folder: Option<&str>,
        words: &[String],
        cats: &[(String, bool)],
        top: u32,
    ) -> Result<Vec<Row>> {
        let mut sql = format!("SELECT {} FROM mails WHERE (?1 IS NULL OR folder = ?1)", Self::COLS);
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(folder.map(str::to_owned))];
        for w in words.iter().take(10) {
            args.push(Box::new(format!("%{}%", w.replace(['%', '_', '\\'], ""))));
            sql.push_str(&format!(" AND search LIKE ?{}", args.len()));
        }
        for (c, wanted) in cats.iter().take(10) {
            // the column is the names with a line break between, so a whole name is matched
            args.push(Box::new(format!("\n{c}\n")));
            sql.push_str(&format!(
                " AND instr(lower(char(10) || categories || char(10)), lower(?{})) {}",
                args.len(),
                if *wanted { "> 0" } else { "= 0" }
            ));
        }
        args.push(Box::new(top));
        sql.push_str(&format!(" ORDER BY received DESC LIMIT ?{}", args.len()));
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), Self::row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn get(&self, id: i64) -> Result<Option<Row>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {} FROM mails WHERE id = ?1", Self::COLS),
                params![id],
                Self::row,
            )
            .optional()?)
    }

    pub fn raw(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT raw FROM mails WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?)
    }

    /// (unread, all) of a folder
    pub fn counts(&self, folder: &str) -> Result<(u32, u32)> {
        Ok(self.conn.query_row(
            "SELECT coalesce(sum(seen = 0), 0), count(*) FROM mails WHERE folder = ?1",
            params![folder],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn total_size(&self) -> Result<u64> {
        let s: i64 = self
            .conn
            .query_row("SELECT coalesce(sum(size), 0) FROM mails", [], |r| r.get(0))?;
        Ok(u64::try_from(s).unwrap_or(0))
    }

    pub fn set_flags(&mut self, id: i64, seen: Option<bool>, flagged: Option<bool>, answered: Option<bool>) -> Result<()> {
        self.conn.execute(
            "UPDATE mails SET seen = coalesce(?2, seen), flagged = coalesce(?3, flagged),
             answered = coalesce(?4, answered) WHERE id = ?1",
            params![id, seen, flagged, answered],
        )?;
        Ok(())
    }

    /// The categories of a mail, the list replaces the old one. The caller checks the names.
    pub fn set_categories(&mut self, id: i64, cats: &[String]) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE mails SET categories = ?2 WHERE id = ?1",
            params![id, cats.join("\n")],
        )?;
        if n == 0 {
            bail!("that mail is not here anymore");
        }
        Ok(())
    }

    /// Every category on a mail here, no doubles (case blind), at most 200.
    pub fn categories_in_use(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT categories FROM mails WHERE categories != '' LIMIT 2000",
        )?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        let mut out: Vec<String> = Vec::new();
        for row in rows {
            for c in split_categories(&row?) {
                if out.len() < 200 && !out.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
                    out.push(c);
                }
            }
        }
        Ok(out)
    }

    /// A mail that is not here anymore is no error: the app tried it again for ever.
    pub fn move_to(&mut self, id: i64, folder: &str) -> Result<()> {
        if !is_folder(folder) {
            bail!("no such folder");
        }
        let n = self
            .conn
            .execute("UPDATE mails SET folder = ?2 WHERE id = ?1", params![id, folder])?;
        if n == 0 {
            tracing::info!("pop: a mail to move was gone already");
        }
        Ok(())
    }

    /// Gone for good. The uidl stays, so the server copy is not fetched again.
    pub fn remove(&mut self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM mails WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// A saved draft: the older copy with the same token is replaced.
    pub fn save_draft(&mut self, token: &str, raw: &[u8], now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM mails WHERE draft_token = ?1", params![token])?;
        tx.execute(
            "INSERT INTO mails (folder, received, size, seen, draft_token, head, search, raw)
             VALUES ('drafts', ?1, ?2, 1, ?3, ?4, ?5, ?6)",
            params![now, raw.len() as i64, token, head_of(raw), search_of(raw), raw],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn drop_draft(&mut self, token: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM mails WHERE draft_token = ?1", params![token])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIL: &[u8] = b"From: Ann <ann@x.org>\r\nTo: me@y.org\r\nSubject: Hello there\r\nDate: Mon, 2 Mar 2026 10:00:00 +0000\r\n\r\nSome text about boats\r\n";

    #[test]
    fn mails_in_folders_with_flags_and_moves() {
        let mut l = Local::in_memory().unwrap();
        let id = l.add_fetched("u1", MAIL, 1_800_000_000).unwrap();
        assert_eq!(l.counts("inbox").unwrap(), (1, 1));
        let rows = l.list("inbox", 10, 0).unwrap();
        assert_eq!(rows[0].received, 1_772_445_600);
        assert!(rows[0].head.starts_with(b"From: Ann"));
        l.set_flags(id, Some(true), Some(true), None).unwrap();
        assert_eq!(l.counts("inbox").unwrap(), (0, 1));
        assert_eq!(l.search(None, &["boats".into(), "hello".into()], &[], 10).unwrap().len(), 1);
        assert!(l.search(Some("sentitems"), &["boats".into()], &[], 10).unwrap().is_empty());
        assert!(l.search(None, &["%".into(), "nope".into()], &[], 10).unwrap().is_empty());
        l.move_to(id, "deleteditems").unwrap();
        assert!(l.move_to(id, "nowhere").is_err());
        // gone already: done, for a move and a delete
        l.move_to(id + 99, "deleteditems").unwrap();
        l.remove(id + 99).unwrap();
        assert_eq!(l.counts("deleteditems").unwrap().1, 1);
        assert!(!l.known("u1").unwrap().unwrap().gone);
        l.remove(id).unwrap();
        let k = l.known("u1").unwrap().unwrap();
        assert!(k.gone && k.mail == Some(id));
        l.forget_uidls(&["u1".into()]).unwrap();
        assert!(l.known("u1").unwrap().is_none());
    }

    #[test]
    fn categories_are_kept_and_found() {
        let mut l = Local::in_memory().unwrap();
        let a = l.add("inbox", MAIL, 5, false).unwrap();
        let b = l.add("inbox", MAIL, 6, false).unwrap();
        assert!(l.get(a).unwrap().unwrap().categories.is_empty());
        l.set_categories(a, &["Red".into(), "To Do".into()]).unwrap();
        l.set_categories(b, &["red".into()]).unwrap();
        assert_eq!(l.get(a).unwrap().unwrap().categories, ["Red", "To Do"]);
        assert_eq!(l.categories_in_use().unwrap().len(), 2);
        let hits = |c: &str| l.search(None, &[], &[(c.to_owned(), true)], 10).unwrap().len();
        let without = |c: &str| l.search(None, &[], &[(c.to_owned(), false)], 10).unwrap().len();
        assert_eq!(hits("RED"), 2);
        assert_eq!(without("to do"), 1);
        assert_eq!(hits("to do"), 1);
        // a whole name only
        assert_eq!(hits("To"), 0);
        l.set_categories(a, &[]).unwrap();
        assert!(l.get(a).unwrap().unwrap().categories.is_empty());
        assert!(l.set_categories(9999, &[]).is_err());
    }

    #[test]
    fn an_old_mailbox_gets_the_categories_column() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE mails (id INTEGER PRIMARY KEY AUTOINCREMENT, folder TEXT NOT NULL,
             received INTEGER NOT NULL, size INTEGER NOT NULL, seen INTEGER NOT NULL DEFAULT 0,
             flagged INTEGER NOT NULL DEFAULT 0, answered INTEGER NOT NULL DEFAULT 0,
             draft_token TEXT, head BLOB NOT NULL, search TEXT NOT NULL, raw BLOB NOT NULL);
             INSERT INTO mails (folder, received, size, head, search, raw)
             VALUES ('inbox', 1, 1, x'00', '', x'00');",
        )
        .unwrap();
        let l = Local::init(conn).unwrap();
        assert!(l.list("inbox", 10, 0).unwrap()[0].categories.is_empty());
    }

    #[test]
    fn drafts_replace_their_older_copy() {
        let mut l = Local::in_memory().unwrap();
        l.save_draft("t1", MAIL, 1).unwrap();
        l.save_draft("t1", MAIL, 2).unwrap();
        assert_eq!(l.counts("drafts").unwrap(), (0, 1));
        l.drop_draft("t1").unwrap();
        assert_eq!(l.counts("drafts").unwrap(), (0, 0));
    }

    #[test]
    fn encrypted_file_needs_its_key_and_is_never_removed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pop.db");
        let k1 = "a".repeat(64);
        {
            let mut l = Local::open(&p, &k1).unwrap();
            l.add("inbox", MAIL, 5, false).unwrap();
        }
        assert!(Local::open(&p, &"b".repeat(64)).is_err());
        assert!(Local::open(&p, "short").is_err());
        assert!(p.exists());
        assert_eq!(Local::open(&p, &k1).unwrap().counts("inbox").unwrap(), (1, 1));
    }
}
