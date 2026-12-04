// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Account groups like "Work" and "Home": a name, the accounts in it and if new mail
//! of it may notify. An account is in one group or in none. The folder pane shows the
//! accounts under their group, or only the group that is picked in its switcher.
//! Without groups everything stays like before.

use serde::{Deserialize, Serialize};

/// more groups then this is a broken or hostile file
pub const MAX_GROUPS: usize = 20;
/// the longest name of a group
pub const MAX_GROUP_NAME: usize = 40;
/// longest group id, they are made here ("grp12")
const MAX_GROUP_ID: usize = 16;
/// the heading of the accounts in no group
pub const OTHER_ACCOUNTS: &str = "Other accounts";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountGroup {
    pub id: String,
    pub name: String,
    /// account ids, the order of the pane comes from the account order
    pub accounts: Vec<String>,
    /// new mail of its accounts gives a notification, card and sound
    pub notify: bool,
    /// folded in the folder pane
    pub folded: bool,
    /// minutes between syncs of its accounts, None: same as the general setting
    pub sync_every_mins: Option<u32>,
}

impl Default for AccountGroup {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            accounts: Vec::new(),
            notify: true,
            folded: false,
            sync_every_mins: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountGroups {
    pub groups: Vec<AccountGroup>,
    /// the group the folder pane shows, None: all accounts
    pub chosen: Option<String>,
    /// the heading "Other accounts" is folded
    pub others_folded: bool,
    /// the group "All inboxes" shows, None: all groups
    pub combined: Option<String>,
    /// the group the combined calendar shows, None: all groups
    pub calendar: Option<String>,
}

/// One line of the account part of the folder pane, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneItem {
    /// a group heading; group None is "Other accounts"
    Heading {
        group: Option<String>,
        name: String,
        folded: bool,
    },
    Account(String),
}

/// A group name: one line, no control signs, not too long. Empty: none.
pub fn clean_group_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_GROUP_NAME)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn sane_group_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_GROUP_ID && id.chars().all(|c| c.is_ascii_alphanumeric())
}

impl AccountGroups {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn find(&self, id: &str) -> Option<&AccountGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// the group this account is in
    pub fn group_of(&self, account: &str) -> Option<&AccountGroup> {
        self.groups
            .iter()
            .find(|g| g.accounts.iter().any(|a| a == account))
    }

    /// the group picked in the switcher, None for all accounts
    pub fn chosen_group(&self) -> Option<&AccountGroup> {
        self.chosen.as_deref().and_then(|id| self.find(id))
    }

    /// Is the account shown with the group that is picked now?
    pub fn in_scope(&self, account: &str) -> bool {
        self.chosen_group()
            .is_none_or(|g| g.accounts.iter().any(|a| a == account))
    }

    /// the group "All inboxes" is set to, None for all groups
    pub fn combined_group(&self) -> Option<&AccountGroup> {
        self.combined.as_deref().and_then(|id| self.find(id))
    }

    /// Is the inbox of the account in "All inboxes"? Its own group setting and the
    /// switcher both count.
    pub fn in_combined(&self, account: &str) -> bool {
        self.in_scope(account)
            && self
                .combined_group()
                .is_none_or(|g| g.accounts.iter().any(|a| a == account))
    }

    /// the group the combined calendar is set to, None for all groups
    pub fn calendar_group(&self) -> Option<&AccountGroup> {
        self.calendar.as_deref().and_then(|id| self.find(id))
    }

    /// The combined calendar for this group (None: all groups); unknown is all groups.
    pub fn with_calendar(&self, group: Option<&str>) -> Self {
        Self {
            calendar: group.filter(|g| self.find(g).is_some()).map(str::to_owned),
            ..self.clone()
        }
    }

    /// "All inboxes" for this group (None: all groups); an unknown one is all groups.
    pub fn combine(&self, group: Option<&str>) -> Self {
        Self {
            combined: group.filter(|g| self.find(g).is_some()).map(str::to_owned),
            ..self.clone()
        }
    }

    /// the accounts of `ordered` the picked group shows, in that order
    pub fn scoped(&self, ordered: &[String]) -> Vec<String> {
        ordered.iter().filter(|a| self.in_scope(a)).cloned().collect()
    }

    /// May new mail of this account notify? An account in no group always may.
    pub fn notifies(&self, account: &str) -> bool {
        self.group_of(account).is_none_or(|g| g.notify)
    }

    /// The lines of the pane for these accounts (in the order of the pane, the hidden
    /// ones left out already). No groups: only the accounts, like before. A picked
    /// group: only its accounts, the switcher names the group. Else every group with
    /// accounts under its heading, then "Other accounts" for the rest.
    /// The `active` account is always there, also outside the picked group or under a
    /// folded heading: its folder tree must not vanish.
    pub fn layout(&self, ordered: &[String], active: &str) -> Vec<PaneItem> {
        if self.groups.is_empty() {
            return accounts(ordered.iter().collect());
        }
        if let Some(g) = self.chosen_group() {
            return accounts(
                ordered
                    .iter()
                    .filter(|a| g.accounts.contains(a) || *a == active)
                    .collect(),
            );
        }
        let mut out = Vec::new();
        for g in &self.groups {
            let members: Vec<&String> =
                ordered.iter().filter(|a| g.accounts.contains(a)).collect();
            // a group without accounts here says nothing in the pane, settings has it
            if members.is_empty() {
                continue;
            }
            out.push(PaneItem::Heading {
                group: Some(g.id.clone()),
                name: g.name.clone(),
                folded: g.folded,
            });
            out.extend(accounts(shown(members, g.folded, active)));
        }
        let rest: Vec<&String> = ordered
            .iter()
            .filter(|a| self.group_of(a).is_none())
            .collect();
        if !rest.is_empty() {
            out.push(PaneItem::Heading {
                group: None,
                name: OTHER_ACCOUNTS.into(),
                folded: self.others_folded,
            });
            out.extend(accounts(shown(rest, self.others_folded, active)));
        }
        out
    }

}

/// the accounts under a heading: all, or none when it is folded. Also the open one
/// goes: kept under a folded heading it looked like the fold did not work
fn shown<'a>(members: Vec<&'a String>, folded: bool, _active: &str) -> Vec<&'a String> {
    if folded { Vec::new() } else { members }
}

/// Has the picked group no account at all that the pane can show? The open one does
/// not count when it is not in the group.
pub fn chosen_is_empty(groups: &AccountGroups, ordered: &[String]) -> bool {
    groups
        .chosen_group()
        .is_some_and(|g| !ordered.iter().any(|a| g.accounts.contains(a)))
}

fn accounts(list: Vec<&String>) -> Vec<PaneItem> {
    list.into_iter().cloned().map(PaneItem::Account).collect()
}

impl AccountGroups {
    /// A new group at the end, with its id. An empty name becomes "Group".
    pub fn with_new_group(&self, name: &str) -> (Self, Option<String>) {
        if self.groups.len() >= MAX_GROUPS {
            return (self.clone(), None);
        }
        let n = (1..)
            .find(|n| self.find(&format!("grp{n}")).is_none())
            .unwrap_or(1);
        let id = format!("grp{n}");
        let name = Some(clean_group_name(name))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Group".into());
        let mut groups = self.groups.clone();
        groups.push(AccountGroup {
            id: id.clone(),
            name,
            ..AccountGroup::default()
        });
        (
            Self {
                groups,
                ..self.clone()
            },
            Some(id),
        )
    }

    fn map_group(&self, id: &str, f: impl Fn(&AccountGroup) -> AccountGroup) -> Self {
        Self {
            groups: self
                .groups
                .iter()
                .map(|g| if g.id == id { f(g) } else { g.clone() })
                .collect(),
            ..self.clone()
        }
    }

    /// An other name; an empty one keeps the old name.
    pub fn renamed(&self, id: &str, name: &str) -> Self {
        let name = clean_group_name(name);
        if name.is_empty() {
            return self.clone();
        }
        self.map_group(id, |g| AccountGroup {
            name: name.clone(),
            ..g.clone()
        })
    }

    /// The group goes, its accounts are in no group then.
    pub fn without_group(&self, id: &str) -> Self {
        Self {
            groups: self.groups.iter().filter(|g| g.id != id).cloned().collect(),
            chosen: self.chosen.clone().filter(|c| c != id),
            others_folded: self.others_folded,
            combined: self.combined.clone().filter(|c| c != id),
            calendar: self.calendar.clone().filter(|c| c != id),
        }
    }

    /// One place up or down.
    pub fn moved(&self, id: &str, up: bool) -> Self {
        let mut groups = self.groups.clone();
        let Some(i) = groups.iter().position(|g| g.id == id) else {
            return self.clone();
        };
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        if let Some(j) = j.filter(|j| *j < groups.len()) {
            groups.swap(i, j);
        }
        Self {
            groups,
            ..self.clone()
        }
    }

    /// The account in this group (None: in no group), out of the one it was in.
    pub fn with_member(&self, account: &str, group: Option<&str>) -> Self {
        let left = self.without_account(account);
        match group.filter(|g| left.find(g).is_some()) {
            Some(g) => left.map_group(g, |grp| AccountGroup {
                accounts: grp
                    .accounts
                    .iter()
                    .cloned()
                    .chain(std::iter::once(account.to_owned()))
                    .collect(),
                ..grp.clone()
            }),
            None => left,
        }
    }

    /// The account is in no group anymore (it was removed).
    pub fn without_account(&self, account: &str) -> Self {
        Self {
            groups: self
                .groups
                .iter()
                .map(|g| AccountGroup {
                    accounts: g.accounts.iter().filter(|a| *a != account).cloned().collect(),
                    ..g.clone()
                })
                .collect(),
            ..self.clone()
        }
    }

    /// Fold or unfold a heading; None is "Other accounts".
    pub fn toggled_fold(&self, group: Option<&str>) -> Self {
        match group {
            Some(id) => self.map_group(id, |g| AccountGroup {
                folded: !g.folded,
                ..g.clone()
            }),
            None => Self {
                others_folded: !self.others_folded,
                ..self.clone()
            },
        }
    }

    pub fn toggled_notify(&self, id: &str) -> Self {
        self.map_group(id, |g| AccountGroup {
            notify: !g.notify,
            ..g.clone()
        })
    }

    /// The sync interval of a group, None: same as the general one.
    pub fn with_sync_every(&self, id: &str, mins: Option<u32>) -> Self {
        self.map_group(id, |g| AccountGroup {
            sync_every_mins: mins.map(crate::snap_sync),
            ..g.clone()
        })
    }

    /// Pick a group for the pane; an unknown one is all accounts.
    pub fn choose(&self, group: Option<&str>) -> Self {
        Self {
            chosen: group.filter(|g| self.find(g).is_some()).map(str::to_owned),
            ..self.clone()
        }
    }

    /// The pick after (or before) the one now, round: all accounts, then the groups.
    pub fn next_choice(&self, forward: bool) -> Option<String> {
        let picks: Vec<Option<&str>> = std::iter::once(None)
            .chain(self.groups.iter().map(|g| Some(g.id.as_str())))
            .collect();
        let now = self.chosen_group().map(|g| g.id.as_str());
        let at = picks.iter().position(|p| *p == now).unwrap_or(0);
        let n = picks.len();
        let next = if forward { (at + 1) % n } else { (at + n - 1) % n };
        picks[next].map(str::to_owned)
    }

    /// Clamp what a hand edited file could break: bad or double ids, names, accounts
    /// that are not there (`known`), an account in two groups (the first one keeps it).
    pub fn sanitized(self, known: &[String]) -> Self {
        let mut ids = std::collections::HashSet::new();
        let mut placed = std::collections::HashSet::new();
        let groups: Vec<AccountGroup> = self
            .groups
            .into_iter()
            .filter(|g| sane_group_id(&g.id) && ids.insert(g.id.clone()))
            .take(MAX_GROUPS)
            .map(|g| {
                let name = Some(clean_group_name(&g.name))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Group".into());
                let accounts = g
                    .accounts
                    .into_iter()
                    .filter(|a| known.contains(a) && placed.insert(a.clone()))
                    .collect();
                AccountGroup {
                    name,
                    accounts,
                    ..g
                }
            })
            .collect();
        let chosen = self
            .chosen
            .filter(|c| groups.iter().any(|g| &g.id == c));
        let combined = self
            .combined
            .filter(|c| groups.iter().any(|g| &g.id == c));
        let calendar = self
            .calendar
            .filter(|c| groups.iter().any(|g| &g.id == c));
        Self {
            groups,
            chosen,
            others_folded: self.others_folded,
            combined,
            calendar,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Work: primary and s1, Home: g1; a1 is in no group
    fn two() -> AccountGroups {
        let (g, work) = AccountGroups::default().with_new_group("Work");
        let (g, home) = g.with_new_group("Home");
        let (work, home) = (work.unwrap(), home.unwrap());
        g.with_member("primary", Some(&work))
            .with_member("s1", Some(&work))
            .with_member("g1", Some(&home))
    }

    #[test]
    fn all_inboxes_can_show_one_group() {
        let g = two();
        let work = g.groups[0].id.clone();
        // all groups: every inbox, also of an account in no group
        assert!(g.in_combined("primary") && g.in_combined("g1") && g.in_combined("a1"));
        let w = g.combine(Some(&work));
        assert!(w.in_combined("primary") && w.in_combined("s1"));
        assert!(!w.in_combined("g1") && !w.in_combined("a1"));
        // a group that is gone falls back to all groups
        assert_eq!(g.combine(Some("nope")).combined, None);
        assert_eq!(w.without_group(&work).combined, None);
        // the calendar the same way, on its own
        let c = g.with_calendar(Some(&work));
        assert_eq!(c.calendar_group().map(|x| x.name.as_str()), Some("Work"));
        assert_eq!(c.combined, None);
        assert_eq!(c.without_group(&work).calendar, None);
        assert_eq!(g.with_calendar(Some("nope")).calendar, None);
    }

    fn acc(id: &str) -> PaneItem {
        PaneItem::Account(id.into())
    }

    fn head(group: Option<&str>, name: &str, folded: bool) -> PaneItem {
        PaneItem::Heading {
            group: group.map(str::to_owned),
            name: name.into(),
            folded,
        }
    }

    #[test]
    fn no_groups_is_the_plain_list() {
        let order = ids(&["primary", "a1", "g1"]);
        let g = AccountGroups::default();
        assert_eq!(g.layout(&order, "primary"), vec![acc("primary"), acc("a1"), acc("g1")]);
        assert!(g.in_scope("a1"));
        assert!(g.notifies("a1"));
        assert_eq!(g.scoped(&order), order);
    }

    #[test]
    fn layout_puts_accounts_under_their_group_in_account_order() {
        let order = ids(&["s1", "a1", "g1", "primary"]);
        assert_eq!(
            two().layout(&order, "s1"),
            vec![
                head(Some("grp1"), "Work", false),
                acc("s1"),
                acc("primary"),
                head(Some("grp2"), "Home", false),
                acc("g1"),
                head(None, OTHER_ACCOUNTS, false),
                acc("a1"),
            ]
        );
    }

    #[test]
    fn folded_headings_hide_their_accounts() {
        let order = ids(&["primary", "s1", "g1", "a1"]);
        let g = two().toggled_fold(Some("grp1")).toggled_fold(None);
        assert_eq!(
            g.layout(&order, "g1"),
            vec![
                head(Some("grp1"), "Work", true),
                head(Some("grp2"), "Home", false),
                acc("g1"),
                head(None, OTHER_ACCOUNTS, true),
            ]
        );
        // also the open account goes under its folded heading, folded is folded
        for open in ["s1", "a1"] {
            assert_eq!(
                g.layout(&order, open),
                vec![
                    head(Some("grp1"), "Work", true),
                    head(Some("grp2"), "Home", false),
                    acc("g1"),
                    head(None, OTHER_ACCOUNTS, true),
                ]
            );
        }
        // and open again
        assert!(!g.toggled_fold(Some("grp1")).find("grp1").unwrap().folded);
    }

    #[test]
    fn empty_group_and_no_rest_have_no_heading() {
        let order = ids(&["primary", "s1"]);
        assert_eq!(
            two().layout(&order, "primary"),
            vec![head(Some("grp1"), "Work", false), acc("primary"), acc("s1")]
        );
    }

    #[test]
    fn a_chosen_group_shows_only_its_accounts_without_heading() {
        let order = ids(&["primary", "a1", "s1", "g1"]);
        let g = two().choose(Some("grp1"));
        assert_eq!(g.layout(&order, "s1"), vec![acc("primary"), acc("s1")]);
        assert_eq!(g.scoped(&order), ids(&["primary", "s1"]));
        assert!(!g.in_scope("a1"));
        // after a restart the open account can be outside it: it stays in the pane
        assert_eq!(
            g.layout(&order, "a1"),
            vec![acc("primary"), acc("a1"), acc("s1")]
        );
        assert!(!chosen_is_empty(&g, &order));
        // a group with none of its accounts there
        let home = two().choose(Some("grp2"));
        assert!(chosen_is_empty(&home, &ids(&["primary", "a1"])));
        assert!(!chosen_is_empty(&two(), &ids(&["primary"])), "no pick");
        // unknown: all accounts
        assert_eq!(two().choose(Some("nope")).chosen, None);
    }

    #[test]
    fn an_account_is_in_one_group_only() {
        let g = two().with_member("primary", Some("grp2"));
        assert_eq!(g.group_of("primary").map(|g| g.name.as_str()), Some("Home"));
        assert!(!g.find("grp1").unwrap().accounts.contains(&"primary".to_owned()));
        let g = g.with_member("primary", None);
        assert!(g.group_of("primary").is_none());
        // a group that is not there: in none
        assert!(two().with_member("a1", Some("x")).group_of("a1").is_none());
    }

    #[test]
    fn removed_account_and_group_leave_clean() {
        let g = two().without_account("s1");
        assert_eq!(g.find("grp1").unwrap().accounts, ids(&["primary"]));
        let g = two().choose(Some("grp1")).without_group("grp1");
        assert!(g.find("grp1").is_none());
        assert_eq!(g.chosen, None);
        assert!(g.group_of("primary").is_none());
    }

    #[test]
    fn rename_move_and_new_ids() {
        let g = two().renamed("grp1", "  Office\n ").renamed("grp2", "   ");
        assert_eq!(g.find("grp1").unwrap().name, "Office");
        assert_eq!(g.find("grp2").unwrap().name, "Home");
        let g = g.moved("grp2", true);
        assert_eq!(g.groups[0].id, "grp2");
        assert_eq!(g.moved("grp2", true), g);
        // a free id, also after a delete
        let (g, id) = g.without_group("grp2").with_new_group("");
        assert_eq!(id.as_deref(), Some("grp2"));
        assert_eq!(g.find("grp2").unwrap().name, "Group");
    }

    #[test]
    fn notify_per_group() {
        let g = two().toggled_notify("grp1");
        assert!(!g.notifies("primary"));
        assert!(g.notifies("g1"));
        assert!(g.notifies("a1"));
    }

    #[test]
    fn next_choice_goes_round() {
        let g = two();
        assert_eq!(g.next_choice(true).as_deref(), Some("grp1"));
        assert_eq!(g.next_choice(false).as_deref(), Some("grp2"));
        let g = g.choose(Some("grp2"));
        assert_eq!(g.next_choice(true), None);
        assert_eq!(AccountGroups::default().next_choice(true), None);
    }

    #[test]
    fn sanitize_drops_what_is_wrong() {
        let known = ids(&["primary", "a1"]);
        let g = AccountGroups {
            groups: vec![
                AccountGroup {
                    id: "grp1".into(),
                    name: "x".repeat(100),
                    accounts: ids(&["primary", "gone", "primary"]),
                    ..AccountGroup::default()
                },
                AccountGroup {
                    id: "grp1".into(),
                    name: "double".into(),
                    ..AccountGroup::default()
                },
                AccountGroup {
                    id: "bad id!".into(),
                    ..AccountGroup::default()
                },
                AccountGroup {
                    id: "grp3".into(),
                    name: "\u{7}".into(),
                    accounts: ids(&["primary", "a1"]),
                    ..AccountGroup::default()
                },
            ],
            chosen: Some("grp9".into()),
            others_folded: true,
            combined: Some("grp9".into()),
            calendar: Some("grp9".into()),
        }
        .sanitized(&known);
        assert_eq!(g.combined, None);
        assert_eq!(g.calendar, None);
        assert_eq!(g.groups.len(), 2);
        assert_eq!(g.groups[0].name.chars().count(), MAX_GROUP_NAME);
        assert_eq!(g.groups[0].accounts, ids(&["primary"]));
        // primary was taken already, a1 stays
        assert_eq!(g.groups[1].name, "Group");
        assert_eq!(g.groups[1].accounts, ids(&["a1"]));
        assert_eq!(g.chosen, None);
        assert!(g.others_folded);
    }

    #[test]
    fn not_more_than_the_cap() {
        let mut g = AccountGroups::default();
        for i in 0..MAX_GROUPS {
            g = g.with_new_group(&format!("G{i}")).0;
        }
        let (same, id) = g.with_new_group("one more");
        assert_eq!(id, None);
        assert_eq!(same.groups.len(), MAX_GROUPS);
    }

    #[test]
    fn old_file_without_groups_reads() {
        let g: AccountGroups = serde_json::from_str("{}").unwrap();
        assert!(g.is_empty());
        let g: AccountGroup = serde_json::from_str(r#"{"id":"grp1","name":"W"}"#).unwrap();
        assert!(g.notify);
    }
}
