// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The quick jump list of Ctrl+K, like teams has it: one field, the hits in groups
//! (folders, accounts, people, mails, events, settings, commands). This part is only
//! the list itself, what is shown and in which order, the view is in jump_view.rs.

use lang::{tr, trc};
use std::collections::HashSet;

use gpui_kit::assets::IconName;

use crate::settings::Section;

/// rows of a group before its "Show more"
pub(crate) const CAP: usize = 4;
/// mails asked from the cache, at most
pub(crate) const MAIL_MAX: usize = 8;
/// what a group has after Show more, at most
const GROUP_MAX: usize = 20;
/// the recent picks kept
const RECENT_MAX: usize = 6;
/// events further away than this are no hits without a query
const EVENT_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Group {
    Recent,
    Folders,
    Accounts,
    People,
    Mails,
    Events,
    Settings,
    Commands,
}

impl Group {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Group::Recent => tr!("Recent"),
            Group::Folders => tr!("Folders"),
            Group::Accounts => tr!("Accounts"),
            Group::People => tr!("People"),
            Group::Mails => tr!("Mail"),
            Group::Events => tr!("Calendar"),
            Group::Settings => tr!("Settings"),
            Group::Commands => tr!("Commands"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cmd {
    NewMail,
    NewEvent,
    NewContact,
    Sync,
    GoOffline,
    Stats,
    Calendar,
    People,
    Todo,
    Shortcuts,
}

impl Cmd {
    pub(crate) const ALL: [Cmd; 10] = [
        Cmd::NewMail,
        Cmd::NewEvent,
        Cmd::NewContact,
        Cmd::Sync,
        Cmd::GoOffline,
        Cmd::Stats,
        Cmd::Calendar,
        Cmd::People,
        Cmd::Todo,
        Cmd::Shortcuts,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Cmd::NewMail => tr!("New mail"),
            Cmd::NewEvent => tr!("New event"),
            Cmd::NewContact => tr!("New contact"),
            Cmd::Sync => tr!("Sync now"),
            Cmd::GoOffline => tr!("Go offline"),
            Cmd::Stats => tr!("Open Statistics"),
            Cmd::Calendar => tr!("Open Calendar"),
            Cmd::People => tr!("Open People"),
            Cmd::Todo => tr!("Open To Do"),
            Cmd::Shortcuts => tr!("Keyboard shortcuts"),
        }
    }

    fn words(self) -> &'static str {
        match self {
            Cmd::NewMail => trc!("search words|compose write message"),
            Cmd::NewEvent => trc!("search words|meeting appointment calendar"),
            Cmd::NewContact => trc!("search words|person people address"),
            Cmd::Sync => trc!("search words|send receive refresh"),
            Cmd::GoOffline => trc!("search words|offline disconnect stop"),
            Cmd::Stats => trc!("search words|statistics numbers chart"),
            Cmd::Calendar => trc!("search words|agenda week"),
            Cmd::People => trc!("search words|contacts"),
            Cmd::Todo => trc!("search words|tasks"),
            Cmd::Shortcuts => trc!("search words|keys help"),
        }
    }

    pub(crate) fn icon(self) -> IconName {
        match self {
            Cmd::NewMail => IconName::SquarePen,
            Cmd::NewEvent | Cmd::Calendar => IconName::Calendar,
            Cmd::NewContact => IconName::UserPlus,
            Cmd::Sync => IconName::RefreshCw,
            Cmd::GoOffline => IconName::CloudOff,
            Cmd::Stats => IconName::ChartPie,
            Cmd::People => IconName::User,
            Cmd::Todo => IconName::SquareCheck,
            Cmd::Shortcuts => IconName::Keyboard,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    Folder { account: String, id: String },
    Account(String),
    Contact(String),
    /// a recent recipient without a card: a new mail to it
    Address(String),
    Mail {
        account: String,
        folder: String,
        id: String,
    },
    Event { id: String, start: i64 },
    Settings(Section),
    Command(Cmd),
    /// show one account group (None: all accounts)
    Group(Option<String>),
}

impl Target {
    /// Still good after account `id` is removed. A contact, address or event does not
    /// say of which account it is, so those go too.
    fn stays_without(&self, id: &str) -> bool {
        match self {
            Target::Folder { account, .. } | Target::Mail { account, .. } => account != id,
            Target::Account(a) => a != id,
            Target::Contact(_) | Target::Address(_) | Target::Event { .. } => false,
            Target::Settings(_) | Target::Command(_) | Target::Group(_) => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Look {
    Avatar(String),
    Icon(IconName),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    pub group: Group,
    pub title: String,
    pub sub: String,
    pub look: Look,
    pub target: Target,
}

/// One line of the list: a group name, a hit, or the Show more of a group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Row {
    Header(Group),
    Hit(usize),
    More(Group, usize),
}

impl Row {
    pub(crate) fn pickable(self) -> bool {
        !matches!(self, Row::Header(_))
    }
}

/// What the shell knows, plain, so the list can be made in a test.
#[derive(Debug, Default, Clone)]
pub(crate) struct Sources {
    /// (account id, account name, folder id, folder name, favorite)
    pub folders: Vec<(String, String, String, String, bool)>,
    /// (id, name)
    pub accounts: Vec<(String, String)>,
    /// (id, name, address, company)
    pub contacts: Vec<(String, String, String, String)>,
    /// "Name <address>" seen in the cache, from the background
    pub addresses: Vec<String>,
    /// (account, folder, id, subject, from, received), from the background
    pub mails: Vec<(String, String, String, String, String, i64)>,
    /// (id, subject, start, place)
    pub events: Vec<(String, String, i64, String)>,
    pub recent: Vec<Item>,
    pub now: i64,
    /// account groups (id, name), empty without groups
    pub groups: Vec<(String, String)>,
    /// settings pages that do not apply to the accounts there are (no gateway page
    /// without a browser account), left out of the hits
    pub hidden_sections: Vec<Section>,
}

/// All words of the query are somewhere in the text, any case.
pub(crate) fn hit(text: &str, q: &str) -> bool {
    let t = text.to_lowercase();
    q.split_whitespace().all(|w| t.contains(&w.to_lowercase()))
}

/// Name and address out of "Name <address>".
pub(crate) fn split_address(s: &str) -> (String, String) {
    match (s.rfind('<'), s.rfind('>')) {
        (Some(a), Some(b)) if a < b => {
            let addr = s[a + 1..b].trim().to_owned();
            let name = s[..a].trim().trim_matches('"').trim().to_owned();
            (if name.is_empty() { addr.clone() } else { name }, addr)
        }
        _ => (s.trim().to_owned(), s.trim().to_owned()),
    }
}

fn item(group: Group, title: &str, sub: &str, look: Look, target: Target) -> Item {
    Item {
        group,
        title: title.to_owned(),
        sub: sub.to_owned(),
        look,
        target,
    }
}

/// Ctrl+Shift+V: the folders of `account` to move the mails to, all of them (not only
/// the favorites) without a query, the folder they are in now left out.
pub(crate) fn move_folders(s: &Sources, account: &str, now_in: Option<&str>, q: &str) -> Vec<Item> {
    let mut list: Vec<&(String, String, String, String, bool)> = s
        .folders
        .iter()
        .filter(|f| f.0 == account && Some(f.2.as_str()) != now_in && hit(&f.3, q))
        .collect();
    list.sort_by_key(|f| !f.4);
    list.into_iter()
        .map(|(acc, _, id, name, fav)| {
            item(
                Group::Folders,
                name,
                if *fav { tr!("Favorite") } else { "" },
                Look::Icon(IconName::FolderInput),
                Target::Folder {
                    account: acc.clone(),
                    id: id.clone(),
                },
            )
        })
        .collect()
}

fn folders(s: &Sources, q: &str) -> Vec<Item> {
    let mut list: Vec<&(String, String, String, String, bool)> = s
        .folders
        .iter()
        .filter(|f| if q.is_empty() { f.4 } else { hit(&f.3, q) })
        .collect();
    // favorites first, else the order of the tree
    list.sort_by_key(|f| !f.4);
    list.into_iter()
        .map(|(acc, acc_name, id, name, fav)| {
            let sub = if *fav { format!("{acc_name} · Favorite") } else { acc_name.clone() };
            item(
                Group::Folders,
                name,
                &sub,
                Look::Icon(IconName::Folder),
                Target::Folder {
                    account: acc.clone(),
                    id: id.clone(),
                },
            )
        })
        .collect()
}

fn people(s: &Sources, q: &str) -> Vec<Item> {
    if q.is_empty() {
        return Vec::new();
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Item> = s
        .contacts
        .iter()
        .filter(|(_, n, a, c)| hit(n, q) || hit(a, q) || hit(c, q))
        .map(|(id, n, a, c)| {
            seen.insert(a.to_lowercase());
            let sub = if c.is_empty() { a.clone() } else { format!("{a} · {c}") };
            item(Group::People, n, &sub, Look::Avatar(n.clone()), Target::Contact(id.clone()))
        })
        .collect();
    for raw in &s.addresses {
        let (name, addr) = split_address(raw);
        // the cache gave them for this query, a later keystroke can be narrower
        if addr.is_empty() || !(hit(&name, q) || hit(&addr, q)) || !seen.insert(addr.to_lowercase()) {
            continue;
        }
        out.push(item(
            Group::People,
            &name,
            &format!("{addr} · Recent"),
            Look::Avatar(name.clone()),
            Target::Address(addr),
        ));
    }
    out
}

fn mails(s: &Sources, when: &dyn Fn(i64) -> String) -> Vec<Item> {
    s.mails
        .iter()
        .take(MAIL_MAX)
        .map(|(acc, folder, id, subject, from, at)| {
            let title = if subject.trim().is_empty() { tr!("(no subject)") } else { subject };
            item(
                Group::Mails,
                title,
                &format!("{from} · {}", when(*at)),
                Look::Avatar(from.clone()),
                Target::Mail {
                    account: acc.clone(),
                    folder: folder.clone(),
                    id: id.clone(),
                },
            )
        })
        .collect()
}

/// Coming events within 30 days; with a query only the ones that match.
fn events(s: &Sources, q: &str, when: &dyn Fn(i64) -> String) -> Vec<Item> {
    let until = s.now + EVENT_DAYS * 86_400;
    let mut list: Vec<&(String, String, i64, String)> = s
        .events
        .iter()
        .filter(|e| e.2 >= s.now - 3600 && e.2 <= until)
        .filter(|e| q.is_empty() || hit(&e.1, q) || hit(&e.3, q))
        .collect();
    list.sort_by_key(|e| e.2);
    list.dedup_by(|a, b| a.0 == b.0);
    list.into_iter()
        .map(|(id, subject, start, place)| {
            let sub = if place.is_empty() { when(*start) } else { format!("{} · {place}", when(*start)) };
            item(
                Group::Events,
                subject,
                &sub,
                Look::Icon(IconName::Calendar),
                Target::Event {
                    id: id.clone(),
                    start: *start,
                },
            )
        })
        .collect()
}

fn settings(q: &str, hidden: &[Section]) -> Vec<Item> {
    if q.is_empty() {
        return Vec::new();
    }
    SECTIONS
        .iter()
        .filter(|s| s.matches(q) && !hidden.contains(s))
        .map(|s| item(Group::Settings, s.label(), tr!("Settings"), Look::Icon(s.icon()), Target::Settings(*s)))
        .collect()
}

fn commands(q: &str, can_offline: bool) -> Vec<Item> {
    Cmd::ALL
        .iter()
        .filter(|c| can_offline || **c != Cmd::GoOffline)
        .filter(|c| q.is_empty() || hit(&format!("{} {}", c.label(), c.words()), q))
        .map(|c| item(Group::Commands, c.label(), "", Look::Icon(c.icon()), Target::Command(*c)))
        .collect()
}

/// "Switch to group Work" for every group, and back to all accounts.
fn group_commands(groups: &[(String, String)], q: &str) -> Vec<Item> {
    if groups.is_empty() {
        return Vec::new();
    }
    let all = (tr!("Show all accounts").to_owned(), None);
    std::iter::once(all)
        .chain(groups.iter().map(|(id, n)| (tr!("Switch to group {n}", n = n), Some(id.clone()))))
        .filter(|(t, _)| q.is_empty() || hit(&tr!("{t} account group", t = t), q))
        .map(|(t, id)| item(Group::Commands, &t, "", Look::Icon(IconName::Users), Target::Group(id)))
        .collect()
}

pub(crate) fn all_sections() -> Vec<Section> {
    SECTIONS.to_vec()
}

const SECTIONS: [Section; 28] = [
    Section::General,
    Section::Notifications,
    Section::Appearance,
    Section::Mail,
    Section::Compose,
    Section::Sync,
    Section::Translate,
    Section::Signatures,
    Section::AutoReplies,
    Section::Rules,
    Section::Privacy,
    Section::Encryption,
    Section::Storage,
    Section::StorageOffline,
    Section::StorageCleanup,
    Section::Regional,
    Section::Calendar,
    Section::Lock,
    Section::Shortcuts,
    Section::Todo,
    Section::Agents,
    Section::Mcp,
    Section::Account,
    Section::DavAccounts,
    Section::Gateway,
    Section::Developer,
    Section::Help,
    Section::About,
];

/// The hits for `q`, grouped and in the order of the list. An empty query gives the
/// recent picks, the favorites, the accounts, what comes in the calendar and the commands.
pub(crate) fn build(s: &Sources, q: &str, can_offline: bool, when: &dyn Fn(i64) -> String) -> Vec<Item> {
    let q = q.trim();
    let mut out = Vec::new();
    if q.is_empty() {
        out.extend(s.recent.iter().take(RECENT_MAX).cloned().map(|i| Item {
            group: Group::Recent,
            ..i
        }));
    }
    let accounts = s
        .accounts
        .iter()
        .filter(|(_, n)| q.is_empty() || hit(n, q))
        .map(|(id, n)| item(Group::Accounts, n, tr!("Account"), Look::Avatar(n.clone()), Target::Account(id.clone())));
    let parts = [
        folders(s, q),
        accounts.collect(),
        people(s, q),
        mails(s, when),
        events(s, q, when),
        settings(q, &s.hidden_sections),
        [group_commands(&s.groups, q), commands(q, can_offline)].concat(),
    ];
    for part in parts {
        out.extend(part.into_iter().take(GROUP_MAX));
    }
    out
}

/// The lines for the hits: each group with its name, at most CAP hits unless it is
/// opened with Show more.
pub(crate) fn rows(items: &[Item], open: &HashSet<Group>) -> Vec<Row> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let g = items[i].group;
        let end = items[i..].iter().position(|x| x.group != g).map_or(items.len(), |n| i + n);
        out.push(Row::Header(g));
        let shown = if open.contains(&g) { end - i } else { (end - i).min(CAP) };
        out.extend((i..i + shown).map(Row::Hit));
        if shown < end - i {
            out.push(Row::More(g, end - i - shown));
        }
        i = end;
    }
    out
}

/// The next line that can be picked from `at`, down or up, round at the ends.
pub(crate) fn step(rows: &[Row], at: usize, down: bool) -> usize {
    let n = rows.len();
    if n == 0 {
        return 0;
    }
    let mut i = at.min(n - 1);
    for _ in 0..n {
        i = if down { (i + 1) % n } else { (i + n - 1) % n };
        if rows[i].pickable() {
            return i;
        }
    }
    at
}

/// The first line that can be picked.
pub(crate) fn first(rows: &[Row]) -> usize {
    rows.iter().position(|r| r.pickable()).unwrap_or(0)
}

/// The recent picks without what was of the removed account `id`.
pub(crate) fn without_account(recent: &[Item], id: &str) -> Vec<Item> {
    recent.iter().filter(|r| r.target.stays_without(id)).cloned().collect()
}

/// A pick goes on top of the recent ones, once.
pub(crate) fn remember(recent: &[Item], picked: &Item) -> Vec<Item> {
    let mut out = vec![picked.clone()];
    out.extend(recent.iter().filter(|r| r.target != picked.target).cloned());
    out.truncate(RECENT_MAX);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn when(_: i64) -> String {
        "Mon 10:00".into()
    }

    fn src() -> Sources {
        Sources {
            folders: vec![
                ("a".into(), "pat@example.com".into(), "f1".into(), "Inbox".into(), true),
                ("a".into(), "pat@example.com".into(), "f2".into(), "Projects".into(), false),
                ("b".into(), "lee@example.com".into(), "f3".into(), "Invoices".into(), false),
            ],
            accounts: vec![("a".into(), "pat@example.com".into()), ("b".into(), "lee@example.com".into())],
            contacts: vec![("c1".into(), "Ivy Example".into(), "ivy@example.com".into(), "Example Ltd".into())],
            addresses: vec!["Ivy Example <ivy@example.com>".into(), "Ian Sample <ian@example.com>".into()],
            mails: vec![("a".into(), "f1".into(), "m1".into(), "Invoice April".into(), "Ivy Example".into(), 5)],
            events: vec![
                ("e1".into(), "Invoice review".into(), 1000 + 3600, "Room 1".into()),
                ("e2".into(), "Far away".into(), 1000 + 60 * 86_400, String::new()),
            ],
            recent: Vec::new(),
            hidden_sections: Vec::new(),
            now: 1000,
            groups: Vec::new(),
        }
    }

    #[test]
    fn move_list_is_one_account_without_the_folder_it_is_in() {
        let mut s = src();
        s.folders = vec![
            ("a".into(), "A".into(), "in".into(), "Inbox".into(), true),
            ("a".into(), "A".into(), "arch".into(), "Archive".into(), false),
            ("b".into(), "B".into(), "x".into(), "Archive".into(), false),
        ];
        let all = move_folders(&s, "a", Some("in"), "");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].target, Target::Folder { account: "a".into(), id: "arch".into() });
        assert!(move_folders(&s, "a", None, "nothing").is_empty());
        assert_eq!(move_folders(&s, "a", None, "").len(), 2);
    }

    #[test]
    fn groups_are_commands_to_switch() {
        let mut s = src();
        assert!(!build(&s, "group", false, &when).iter().any(|i| matches!(i.target, Target::Group(_))));
        s.groups = vec![("grp1".into(), "Work".into()), ("grp2".into(), "Home".into())];
        let hits = build(&s, "work", false, &when);
        let g: Vec<&Item> = hits.iter().filter(|i| matches!(i.target, Target::Group(_))).collect();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].title, "Switch to group Work");
        assert_eq!(g[0].target, Target::Group(Some("grp1".into())));
        let all = build(&s, "all accounts", false, &when);
        assert!(all.iter().any(|i| i.target == Target::Group(None)));
    }

    #[test]
    fn words_match_in_any_order_and_case() {
        assert!(hit("Invoice April", "april inv"));
        assert!(!hit("Invoice April", "may"));
        assert!(hit("anything", ""));
    }

    #[test]
    fn address_split() {
        assert_eq!(split_address("Ivy <ivy@example.com>"), ("Ivy".into(), "ivy@example.com".into()));
        assert_eq!(split_address("ivy@example.com"), ("ivy@example.com".into(), "ivy@example.com".into()));
        assert_eq!(split_address("<x@example.com>"), ("x@example.com".into(), "x@example.com".into()));
    }

    #[test]
    fn empty_query_shows_favorites_accounts_events_and_commands() {
        let items = build(&src(), "", true, &when);
        let groups: Vec<Group> = items.iter().map(|i| i.group).collect();
        assert!(groups.contains(&Group::Folders));
        assert!(!groups.contains(&Group::People));
        assert!(!groups.contains(&Group::Settings));
        // only the favorite folder, only the event within 30 days
        assert_eq!(items.iter().filter(|i| i.group == Group::Folders).count(), 1);
        assert_eq!(items.iter().filter(|i| i.group == Group::Events).count(), 1);
        assert!(items.iter().any(|i| i.target == Target::Command(Cmd::NewMail)));
    }

    #[test]
    fn a_query_finds_in_every_group_once() {
        let items = build(&src(), "inv", false, &when);
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        assert!(titles.contains(&"Invoices"));
        assert!(titles.contains(&"Invoice April"));
        assert!(titles.contains(&"Invoice review"));
        assert!(!titles.contains(&"Go offline"));
        let people = build(&src(), "ivy", false, &when);
        // the contact and the recent address of the same person: once
        assert_eq!(people.iter().filter(|i| i.group == Group::People).count(), 1);
        let ian = build(&src(), "ian", false, &when);
        assert!(ian.iter().any(|i| i.target == Target::Address("ian@example.com".into())));
        let set = build(&src(), "theme", false, &when);
        assert!(set.iter().any(|i| i.target == Target::Settings(Section::Appearance)));
    }

    #[test]
    fn groups_are_capped_with_show_more() {
        let many: Vec<Item> = (0..7)
            .map(|n| item(Group::Commands, &format!("c{n}"), "", Look::Icon(IconName::Folder), Target::Account(n.to_string())))
            .collect();
        let r = rows(&many, &HashSet::new());
        assert_eq!(r.len(), 1 + CAP + 1);
        assert_eq!(r.last(), Some(&Row::More(Group::Commands, 3)));
        let open: HashSet<Group> = [Group::Commands].into_iter().collect();
        assert_eq!(rows(&many, &open).len(), 8);
    }

    #[test]
    fn arrows_skip_headers_and_go_round() {
        let items = build(&src(), "", true, &when);
        let r = rows(&items, &HashSet::new());
        let f = first(&r);
        assert!(r[f].pickable());
        assert_ne!(f, 0);
        let up = step(&r, f, false);
        assert!(r[up].pickable());
        assert_eq!(step(&r, up, true), f);
        assert_eq!(step(&[], 0, true), 0);
    }

    #[test]
    fn a_removed_account_leaves_the_recent_picks() {
        let item = |target: Target| Item {
            group: Group::Recent,
            title: "x".into(),
            sub: String::new(),
            look: Look::Icon(IconName::Calendar),
            target,
        };
        let mail = |a: &str| Target::Mail { account: a.into(), folder: "f".into(), id: "m".into() };
        let all = [
            mail("a"),
            mail("b"),
            Target::Account("a".into()),
            Target::Folder { account: "a".into(), id: "f1".into() },
            Target::Address("ivy@example.com".into()),
            Target::Command(Cmd::Sync),
        ]
        .map(item);
        let left: Vec<Target> = without_account(&all, "a").into_iter().map(|i| i.target).collect();
        assert_eq!(left, [mail("b"), Target::Command(Cmd::Sync)]);
    }

    #[test]
    fn recent_keeps_a_pick_once_and_on_top() {
        let a = item(Group::Folders, "A", "", Look::Icon(IconName::Folder), Target::Account("a".into()));
        let b = item(Group::Folders, "B", "", Look::Icon(IconName::Folder), Target::Account("b".into()));
        let r = remember(&remember(&remember(&[], &a), &b), &a);
        assert_eq!(r.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    }
}
