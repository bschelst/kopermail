// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Statistics page: per account what the server says (folders, mails, unread) and
//! what the local cache has, with a few graphs over the cached mail. The counting runs
//! on a worker thread with an own read-only connection per cache, like the search.
//! The demo shows made-up numbers and never reads a cache.

mod account;
mod charts;
mod local;
pub(crate) mod demo;
mod pie;
pub(crate) mod print;
mod view;

use lang::tr;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, TimeZone};
use gpui::Context;
use store::{FolderUsage, SenderCount, Store};

use crate::state::Shell;

/// the per day graph shows this many days, today the last one
pub const DAYS: usize = 30;
/// senders in the graph
pub const TOP_SENDERS: usize = 10;
/// folders in the bar chart of an account
pub const TOP_FOLDERS: usize = 10;
/// senders asked per account, more than shown: merged over the accounts a sender
/// that is 11th in two accounts can still make the top
const SENDERS_ASKED: u32 = 30;
/// mailbox sizes are asked again after this long
const SIZES_FRESH: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// one account may take this long for its size, then it is not known
const SIZE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The counted numbers with the sizes the server gave.
fn with_sizes(d: &StatsData, sizes: &HashMap<String, Option<mail::MailboxSize>>) -> StatsData {
    StatsData {
        accounts: d
            .accounts
            .iter()
            .map(|a| AccountStats {
                server_size: sizes.get(&a.id).copied().flatten().or(a.server_size),
                ..a.clone()
            })
            .collect(),
        made: d.made,
    }
}

#[derive(Default)]
pub struct StatsState {
    pub loading: bool,
    pub data: Option<Arc<StatsData>>,
    /// numbers the countings, only the newest may land
    ticket: u64,
    /// accounts whose folder chart shows the size in stead of the count
    pub by_size: HashSet<String>,
    /// the graphs for one account, None: all of them
    pub scope: Option<String>,
    /// the part of a donut under the mouse: (chart id, part)
    pub hover: Option<(String, usize)>,
    /// mailbox size on the server per account id, None: the server did not give it.
    /// Asked when the page opens, kept a while (the microsoft one walks all folders)
    pub sizes: HashMap<String, Option<mail::MailboxSize>>,
    sizes_at: Option<std::time::Instant>,
    /// a size walk is on its way
    sizing: bool,
}

/// What one counting found, for all accounts.
#[derive(Clone)]
pub struct StatsData {
    pub accounts: Vec<AccountStats>,
    /// unix seconds of the counting
    pub made: i64,
}

/// One account: its folders with server and cache counts, and its graphs.
#[derive(Default, Clone)]
pub struct AccountStats {
    pub id: String,
    pub label: String,
    pub address: String,
    pub kind: &'static str,
    /// the cache file on disk
    pub cache_bytes: u64,
    /// full texts kept offline
    pub bodies: u64,
    /// bytes of those full texts, and of the files of offline mails
    pub text_bytes: u64,
    pub file_bytes: u64,
    pub folders: Vec<FolderUsage>,
    /// received mails per day, oldest first, today the last
    pub days: Vec<u64>,
    /// received mails per hour of the day, local time
    pub hours: [u64; 24],
    pub senders: Vec<SenderCount>,
    /// the cache could not be read, the numbers are empty
    pub failed: Option<String>,
    /// how big the mailbox is on the server, None: not known
    pub server_size: Option<mail::MailboxSize>,
}

impl AccountStats {
    fn sum(&self, f: impl Fn(&FolderUsage) -> u64) -> u64 {
        self.folders.iter().map(f).sum()
    }

    pub fn cached(&self) -> u64 {
        self.sum(|f| f.cached)
    }

    pub fn server_unread(&self) -> u64 {
        self.sum(|f| f.server_unread)
    }

    /// Unread on the server, only for an account the server gave a count for (the rest
    /// of the page shows "not known" for the others, the total must leave them out too)
    pub fn known_unread(&self) -> Option<u64> {
        self.server_total().map(|_| self.server_unread())
    }

    /// Mails on the server, None when the server never gave a count: an imap
    /// account from before that count, while its cache has mail.
    pub fn server_total(&self) -> Option<u64> {
        let total = self.sum(|f| f.server_total);
        (total > 0 || self.cached() == 0).then_some(total)
    }

    /// sum of the sizes the server gave for the cached mails, and how many had one
    pub fn sized(&self) -> (u64, u64) {
        (self.sum(|f| f.bytes), self.sum(|f| f.sized))
    }

    pub fn with_files(&self) -> (u64, u64) {
        (self.sum(|f| f.with_files), self.sum(|f| f.with_files_bytes))
    }

    /// nothing cached yet (a new account, or one that never synced)
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.cached() == 0
    }
}

/// The mailbox sizes over all accounts: the sum of the known ones.
#[derive(Debug, Default, PartialEq)]
pub struct SizeTotal {
    pub used: u64,
    /// the sum of the limits, only when every known account has one
    pub limit: Option<u64>,
    pub known: usize,
    /// labels of the accounts without a size
    pub unknown: Vec<String>,
}

pub fn size_total(accounts: &[AccountStats]) -> SizeTotal {
    let known: Vec<mail::MailboxSize> = accounts.iter().filter_map(|a| a.server_size).collect();
    let limit = if known.is_empty() {
        None
    } else {
        known.iter().map(|s| s.limit).sum::<Option<u64>>()
    };
    SizeTotal {
        used: known.iter().map(|s| s.used).sum(),
        limit,
        known: known.len(),
        unknown: accounts
            .iter()
            .filter(|a| a.server_size.is_none())
            .map(|a| a.label.clone())
            .collect(),
    }
}

/// The line under the total when some accounts have no size. None: all are known,
/// or none (then the figure itself says "not known").
pub fn size_remark(t: &SizeTotal) -> Option<String> {
    if t.known == 0 || t.unknown.is_empty() {
        return None;
    }
    let all = t.known + t.unknown.len();
    let who = match t.unknown.as_slice() {
        [one] => one.clone(),
        [a, b] => tr!("{a} and {b}", a = a, b = b),
        more => tr!("{n} accounts", n = more.len()),
    };
    Some(if t.unknown.len() > 2 {
        tr!("{known} of {all} accounts, the sizes of {who} are not known", known = t.known, all = all, who = who)
    } else {
        tr!("{known} of {all} accounts, the size of {who} is not known", known = t.known, all = all, who = who)
    })
}

/// "2.1 GB", or "2.1 GB of 50 GB" with a limit
pub fn size_text(used: u64, limit: Option<u64>) -> String {
    let short = |b: u64| crate::settings::human_size(b).replace(".0 ", " ");
    match limit {
        Some(l) => tr!("{used} of {limit}", used = short(used), limit = short(l)),
        None => short(used),
    }
}

/// The graphs over the accounts in scope, merged.
#[derive(Default)]
pub struct Merged {
    pub days: Vec<u64>,
    pub hours: [u64; 24],
    pub senders: Vec<SenderCount>,
    pub cached: u64,
    pub with_files: u64,
    pub with_files_bytes: u64,
    pub sized_bytes: u64,
}

pub fn merge<'a>(accounts: impl IntoIterator<Item = &'a AccountStats>) -> Merged {
    let mut m = Merged {
        days: vec![0; DAYS],
        ..Merged::default()
    };
    let mut senders: HashMap<String, SenderCount> = HashMap::new();
    for a in accounts {
        for (d, n) in m.days.iter_mut().zip(&a.days) {
            *d += n;
        }
        for (h, n) in m.hours.iter_mut().zip(a.hours) {
            *h += n;
        }
        for s in &a.senders {
            senders
                .entry(s.address.to_lowercase())
                .and_modify(|x| x.count += s.count)
                .or_insert_with(|| s.clone());
        }
        m.cached += a.cached();
        let (files, files_bytes) = a.with_files();
        m.with_files += files;
        m.with_files_bytes += files_bytes;
        m.sized_bytes += a.sized().0;
    }
    let mut list: Vec<SenderCount> = senders.into_values().collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.address.cmp(&b.address)));
    list.truncate(TOP_SENDERS);
    m.senders = list;
    m
}

/// The 15 minute buckets of the cache as local days (the last `DAYS`, `today` the
/// last one) and local hours of the day. The zone per bucket, so summer time counts.
pub fn spread<Tz: TimeZone>(buckets: &[(i64, u64)], today: NaiveDate, tz: &Tz) -> (Vec<u64>, [u64; 24]) {
    use chrono::Timelike as _;
    let mut days = vec![0u64; DAYS];
    let mut hours = [0u64; 24];
    let first = today - chrono::Days::new(DAYS as u64 - 1);
    for &(start, n) in buckets {
        let Some(at) = tz.timestamp_opt(start, 0).single() else {
            continue;
        };
        let local = at.naive_local();
        hours[local.hour() as usize % 24] += n;
        let day = local.date();
        if day >= first && day <= today {
            let i = (day - first).num_days();
            if let Some(d) = usize::try_from(i).ok().and_then(|i| days.get_mut(i)) {
                *d += n;
            }
        }
    }
    (days, hours)
}

/// 12345 -> "12,345"
pub fn count_text(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    lang::number(out)
}

/// The top of an axis: the max rounded up to 1, 2 or 5 times a power of ten,
/// at least 1 so an empty graph still has an axis.
pub fn nice_max(max: u64) -> u64 {
    if max <= 1 {
        return 1;
    }
    let mut pow = 1u64;
    while pow.saturating_mul(10) < max {
        pow = pow.saturating_mul(10);
    }
    for step in [1u64, 2, 5, 10] {
        let top = pow.saturating_mul(step);
        if top >= max {
            return top;
        }
    }
    max
}

/// Where a counting reads from: one account and its cache.
struct Source {
    id: String,
    label: String,
    address: String,
    kind: &'static str,
    store: Arc<Mutex<Store>>,
}

fn kind_label(k: &settings::AccountKind) -> &'static str {
    match k {
        settings::AccountKind::Microsoft => tr!("Microsoft 365"),
        settings::AccountKind::Personal => "Outlook.com",
        settings::AccountKind::Imap { .. } => "IMAP",
        settings::AccountKind::Pop { .. } => "POP3",
        settings::AccountKind::Shared { .. } => tr!("Shared mailbox"),
    }
}

/// The counting of one cache, on a worker thread. On its own read-only connection so a
/// running sync does not wait on it; the shared one only for a cache in memory.
fn count(src: &Source, today: NaiveDate) -> AccountStats {
    let t = std::time::Instant::now();
    let mut out = AccountStats {
        id: src.id.clone(),
        label: src.label.clone(),
        address: src.address.clone(),
        kind: src.kind,
        days: vec![0; DAYS],
        ..AccountStats::default()
    };
    let spec = src.store.lock().ok().and_then(|s| s.reader_spec());
    let own = spec.and_then(|spec| match spec.open() {
        Ok(r) => Some(r),
        Err(e) => {
            tracing::warn!("stats reader: {e}");
            None
        }
    });
    let run = |s: &Store| -> store::Result<_> {
        Ok((
            s.stats()?,
            s.folder_usage()?,
            s.received_buckets()?,
            s.top_senders(SENDERS_ASKED)?,
            s.local_bytes()?,
        ))
    };
    let got = match &own {
        Some(r) => run(r),
        None => match src.store.lock() {
            Ok(s) => run(&s),
            Err(_) => {
                out.failed = Some(tr!("The cache of this account is not available").into());
                return out;
            }
        },
    };
    match got {
        Ok((stats, folders, buckets, senders, local)) => {
            let (days, hours) = spread(&buckets, today, &chrono::Local);
            out.cache_bytes = stats.bytes;
            out.bodies = stats.bodies;
            out.text_bytes = local.texts;
            out.file_bytes = local.files;
            out.folders = folders;
            out.days = days;
            out.hours = hours;
            out.senders = senders;
        }
        Err(e) => {
            tracing::warn!("stats of {}: {e}", src.id);
            out.failed = Some(tr!("The cache of this account could not be read").into());
        }
    }
    tracing::debug!(account = %src.id, ms = t.elapsed().as_millis() as u64, "stats counted");
    out
}

impl Shell {
    pub fn open_stats(&mut self, cx: &mut Context<Self>) {
        self.view = crate::state::View::Stats;
        self.refresh_stats(cx);
        cx.notify();
    }

    /// The accounts to count, the open one first. The first account that was never
    /// used is no account.
    fn stats_sources(&self) -> Vec<Source> {
        let unused_primary = self.primary_unused();
        let skip = |id: &str| unused_primary && id == crate::accounts::PRIMARY;
        let mut out = Vec::new();
        if !skip(&self.active_id) {
            out.push(Source {
                id: self.active_id.clone(),
                label: self.mailbox_title(),
                address: self.account.as_ref().map(|a| a.1.clone()).unwrap_or_default(),
                kind: kind_label(&self.kind_of(&self.active_id)),
                store: self.store.clone(),
            });
        }
        out.extend(self.others.iter().filter(|o| !skip(&o.id)).map(|o| Source {
            id: o.id.clone(),
            label: self.custom_label(&o.id).unwrap_or_else(|| o.label()),
            address: o.address.clone(),
            kind: kind_label(&o.kind),
            store: o.store.clone(),
        }));
        out
    }

    /// The mailbox size of every account from its server, in the background. Not in
    /// the sync: for microsoft it is a walk over all folders.
    fn ask_sizes(&mut self, sources: &[Source], cx: &mut Context<Self>) {
        let fresh = self.stats.sizes_at.is_some_and(|t| t.elapsed() < SIZES_FRESH);
        if fresh || self.stats.sizing {
            return;
        }
        let jobs: Vec<(String, Option<session::SessionHandle>, bool)> = sources
            .iter()
            .map(|src| {
                let imap = self.kind_of(&src.id).is_mail_server();
                (src.id.clone(), self.handle_for(&src.id), imap)
            })
            .collect();
        self.stats.sizing = true;
        let job = self.rt.spawn(async move {
            let one = |(id, h, imap): (String, Option<session::SessionHandle>, bool)| async move {
                let Some(h) = h else {
                    return (id, None, false);
                };
                match tokio::time::timeout(SIZE_TIMEOUT, mail::mailbox_size(&h, imap)).await {
                    Ok(Ok(size)) => (id, size, true),
                    Ok(Err(e)) => {
                        tracing::warn!("mailbox size of {id}: {e:#}");
                        (id, None, false)
                    }
                    Err(_) => {
                        tracing::warn!("mailbox size of {id}: no answer in time");
                        (id, None, false)
                    }
                }
            };
            let mut out = Vec::new();
            for j in jobs {
                out.push(one(j).await);
            }
            out
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            let _ = this.update(cx, |s, cx| {
                s.stats.sizing = false;
                let Ok(found) = found else {
                    return;
                };
                // a failed one (no session yet) is asked again at the next open
                if found.iter().all(|(_, _, ok)| *ok) {
                    s.stats.sizes_at = Some(std::time::Instant::now());
                }
                s.stats.sizes = found.into_iter().map(|(id, size, _)| (id, size)).collect();
                if let Some(d) = &s.stats.data {
                    s.stats.data = Some(Arc::new(with_sizes(d, &s.stats.sizes)));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Count again, in the background. The old numbers stay until the new ones are there.
    pub fn refresh_stats(&mut self, cx: &mut Context<Self>) {
        self.stats.ticket = self.stats.ticket.wrapping_add(1);
        if !self.settings.general.statistics {
            // off: nothing is counted, an answer still on its way is dropped
            self.stats.loading = false;
            return;
        }
        let ticket = self.stats.ticket;
        let now = chrono::Local::now();
        if self.demo {
            // made up, never a real cache
            self.stats.data = Some(Arc::new(demo::data(now)));
            self.stats.loading = false;
            return;
        }
        let sources = self.stats_sources();
        self.ask_sizes(&sources, cx);
        self.stats.loading = true;
        let today = now.date_naive();
        let labels = self.settings.general.folder_labels.clone();
        let job = self.rt.spawn_blocking(move || {
            // the own folder labels, like in the folder pane
            let accounts = sources
                .iter()
                .map(|s| {
                    let mut a = count(s, today);
                    for f in &mut a.folders {
                        if let Some(l) = labels.iter().find(|l| l.account == a.id && l.folder == f.id) {
                            f.name = l.label.clone();
                        }
                    }
                    a
                })
                .collect();
            StatsData {
                accounts,
                made: now.timestamp(),
            }
        });
        cx.spawn(async move |this, cx| {
            let data = job.await;
            let _ = this.update(cx, |s, cx| {
                if s.stats.ticket != ticket {
                    return;
                }
                s.stats.loading = false;
                match data {
                    Ok(d) => {
                        // an account picked for the graphs that is gone: all again
                        if let Some(id) = &s.stats.scope
                            && !d.accounts.iter().any(|a| &a.id == id)
                        {
                            s.stats.scope = None;
                        }
                        s.stats.data = Some(Arc::new(with_sizes(&d, &s.stats.sizes)));
                    }
                    Err(e) => {
                        tracing::warn!("stats counting stopped: {e}");
                        s.notice = Some(tr!("Statistics: the counting stopped").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn counts_get_commas() {
        assert_eq!(count_text(0), "0");
        assert_eq!(count_text(999), "999");
        assert_eq!(count_text(1000), "1,000");
        assert_eq!(count_text(12345), "12,345");
        assert_eq!(count_text(1_234_567), "1,234,567");
    }

    #[test]
    fn axis_tops_are_round() {
        assert_eq!(nice_max(0), 1);
        assert_eq!(nice_max(1), 1);
        assert_eq!(nice_max(3), 5);
        assert_eq!(nice_max(7), 10);
        assert_eq!(nice_max(10), 10);
        assert_eq!(nice_max(11), 20);
        assert_eq!(nice_max(130), 200);
        assert_eq!(nice_max(4999), 5000);
        assert_eq!(nice_max(u64::MAX), u64::MAX);
    }

    #[test]
    fn buckets_land_on_the_local_day_and_hour() {
        // utc+2: 23:00 utc is 01:00 the next day
        let tz = FixedOffset::east_opt(2 * 3600).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let at = |d: u32, h: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 11, d)
                .unwrap()
                .and_hms_opt(h, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp()
        };
        let buckets = [(at(30, 23), 3), (at(30, 10), 2), (at(1, 10), 7)];
        let (days, hours) = spread(&buckets, today, &tz);
        assert_eq!(days.len(), DAYS);
        // 30 nov 23:00 utc = 1 dec 01:00 local: today
        assert_eq!(days[DAYS - 1], 3);
        assert_eq!(days[DAYS - 2], 2);
        // 1 nov is more than 30 days back: only in the hours
        assert_eq!(days.iter().sum::<u64>(), 5);
        assert_eq!(hours[1], 3);
        assert_eq!(hours[12], 9);
    }

    fn acct(id: &str, total: u64, cached: u64) -> AccountStats {
        AccountStats {
            id: id.into(),
            days: vec![1; DAYS],
            folders: vec![FolderUsage {
                id: "inbox".into(),
                server_total: total,
                cached,
                ..FolderUsage::default()
            }],
            senders: vec![SenderCount {
                address: format!("Boss@{id}.example"),
                name: "Boss".into(),
                count: 4,
            }],
            ..AccountStats::default()
        }
    }

    #[test]
    fn server_total_unknown_only_without_a_count_but_with_mail() {
        assert_eq!(acct("a", 10, 4).server_total(), Some(10));
        assert_eq!(acct("a", 0, 0).server_total(), Some(0));
        assert_eq!(acct("a", 0, 4).server_total(), None);
        assert_eq!(acct("a", 0, 4).known_unread(), None);
        assert!(AccountStats::default().is_empty());
        assert!(!acct("a", 0, 4).is_empty());
    }

    #[test]
    fn merge_adds_up_and_keeps_the_top_senders() {
        let a = acct("a", 10, 4);
        let mut b = acct("b", 10, 6);
        b.senders.push(SenderCount {
            address: "boss@a.example".into(),
            name: "Boss".into(),
            count: 1,
        });
        let m = merge([&a, &b]);
        assert_eq!(m.cached, 10);
        assert!(m.days.iter().all(|d| *d == 2));
        // the same address in other capitals is one sender
        assert_eq!(m.senders[0].count, 5);
        assert_eq!(m.senders.len(), 2);
        assert!(merge(std::iter::empty()).senders.is_empty());
    }

    fn sized(label: &str, size: Option<(u64, Option<u64>)>) -> AccountStats {
        AccountStats {
            id: label.into(),
            label: label.into(),
            server_size: size.map(|(used, limit)| mail::MailboxSize { used, limit }),
            ..AccountStats::default()
        }
    }

    #[test]
    fn size_total_adds_the_known_ones() {
        let all = [sized("A", Some((100, None))), sized("B", None), sized("C", Some((50, None)))];
        let t = size_total(&all);
        assert_eq!(t.used, 150);
        assert_eq!(t.known, 2);
        assert_eq!(t.limit, None);
        assert_eq!(t.unknown, vec!["B".to_owned()]);
        // a limit only when every known account has one
        let both = [sized("A", Some((1, Some(10)))), sized("B", Some((2, Some(20))))];
        assert_eq!(size_total(&both).limit, Some(30));
        let one = [sized("A", Some((1, Some(10)))), sized("B", Some((2, None)))];
        assert_eq!(size_total(&one).limit, None);
        assert_eq!(size_total(&[]), SizeTotal::default());
    }

    #[test]
    fn the_remark_names_what_is_missing() {
        let r = |list: &[AccountStats]| size_remark(&size_total(list));
        let k = |n: &str| sized(n, Some((1, None)));
        let u = |n: &str| sized(n, None);
        assert_eq!(r(&[k("A"), k("B")]), None);
        // none known: the figure itself says not known
        assert_eq!(r(&[u("A"), u("B")]), None);
        assert_eq!(
            r(&[k("A"), k("B"), k("C"), k("D"), k("E"), u("X")]).as_deref(),
            Some("5 of 6 accounts, the size of X is not known")
        );
        assert_eq!(
            r(&[k("A"), u("X"), u("Y")]).as_deref(),
            Some("1 of 3 accounts, the size of X and Y is not known")
        );
        assert_eq!(
            r(&[k("A"), u("X"), u("Y"), u("Z")]).as_deref(),
            Some("1 of 4 accounts, the sizes of 3 accounts are not known")
        );
    }

    #[test]
    fn size_text_with_and_without_limit() {
        const GB: u64 = 1024 * 1024 * 1024;
        assert_eq!(size_text(2 * GB + GB / 10, Some(50 * GB)), "2.1 GB of 50 GB");
        assert_eq!(size_text(1536, None), "1.5 KB");
    }

    #[test]
    fn sizes_land_on_the_counted_accounts() {
        let d = StatsData {
            accounts: vec![sized("A", None), sized("B", None)],
            made: 0,
        };
        let sizes: HashMap<_, _> = [
            ("A".to_owned(), Some(mail::MailboxSize { used: 9, limit: None })),
            ("B".to_owned(), None),
        ]
        .into();
        let out = with_sizes(&d, &sizes);
        assert_eq!(out.accounts[0].server_size.map(|s| s.used), Some(9));
        assert!(out.accounts[1].server_size.is_none());
        // the old data stays as it was
        assert!(d.accounts[0].server_size.is_none());
    }
}
