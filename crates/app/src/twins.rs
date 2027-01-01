// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! All inboxes: the same mail in two accounts, a shared mailbox and your own one or
//! a list you are on twice. Both rows stay, thats correct, but a answer went out from
//! the wrong address sometimes. So both rows get a mark, and the reader names the
//! other account and the address a reply goes out from.
//!
//! The store has no Message-ID header, so a twin is: the same sender, the same
//! subject and almost the same time, in a other account.

use lang::tr;
use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};

/// most seconds between the two copies, the copy for a shared mailbox can come a bit
/// later then the one of the person
pub(crate) const TWIN_WINDOW: i64 = 120;
/// a sender and subject with more mails then this (a robot that sends the same mail
/// every minute) is not looked at, every pair would be a twin
const MAX_GROUP: usize = 40;

/// One row of the list, only what a twin needs.
pub(crate) struct Row<'a> {
    pub id: &'a str,
    pub account: &'a str,
    pub from: &'a str,
    pub subject: &'a str,
    pub received: i64,
}

/// The other copy of a mail: its row and the account it is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Twin {
    pub row: String,
    pub account: String,
}

/// Every row with a copy in a other account, and those copies.
pub(crate) fn find(rows: &[Row<'_>]) -> HashMap<String, Vec<Twin>> {
    let mut groups: HashMap<(String, &str), Vec<&Row<'_>>> = HashMap::new();
    for r in rows {
        let from = r.from.trim();
        // no sender (a draft, a broken mail): nothing to compare
        if from.is_empty() {
            continue;
        }
        groups.entry((from.to_lowercase(), r.subject.trim())).or_default().push(r);
    }
    let mut out: HashMap<String, Vec<Twin>> = HashMap::new();
    for list in groups.values().filter(|l| (2..=MAX_GROUP).contains(&l.len())) {
        for (i, a) in list.iter().enumerate() {
            for b in &list[i + 1..] {
                if a.account == b.account || a.received.abs_diff(b.received) > TWIN_WINDOW as u64 {
                    continue;
                }
                out.entry(a.id.to_owned())
                    .or_default()
                    .push(Twin { row: b.id.to_owned(), account: b.account.to_owned() });
                out.entry(b.id.to_owned())
                    .or_default()
                    .push(Twin { row: a.id.to_owned(), account: a.account.to_owned() });
            }
        }
    }
    out
}

/// A fingerprint of the list, the twins are only searched again when it changed.
pub(crate) fn key_of<'a>(ids: impl IntoIterator<Item = &'a str>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for id in ids {
        id.hash(&mut h);
    }
    h.finish()
}

/// The twins of the last list, kept between paints.
#[derive(Default)]
pub(crate) struct Cache {
    key: Option<u64>,
    map: HashMap<String, Vec<Twin>>,
}

impl Cache {
    /// The twins of `row`, searched again first when the list changed.
    pub(crate) fn of(
        &mut self,
        key: u64,
        rows: impl FnOnce() -> HashMap<String, Vec<Twin>>,
        row: &str,
    ) -> Vec<Twin> {
        if self.key != Some(key) {
            self.map = rows();
            self.key = Some(key);
        }
        self.map.get(row).cloned().unwrap_or_default()
    }
}

/// The list fingerprint without hashing every id on every paint (a row asks for its
/// twins each frame): the count and a few ids spread over the list.
fn list_key(rows: &[outlook_core::MessageSummary]) -> u64 {
    let n = rows.len();
    let picks = [0, n / 4, n / 2, n * 3 / 4, n.saturating_sub(1)];
    let len = n.to_string();
    key_of(
        std::iter::once(len.as_str())
            .chain(picks.iter().filter_map(|&i| rows.get(i)).map(|m| m.id.as_str())),
    )
}

impl crate::state::Shell {
    /// The other copies of a mail in All inboxes, empty elsewhere.
    pub(crate) fn twins_of(&self, row: &str) -> Vec<Twin> {
        if self.selected_folder.as_deref() != Some(crate::accounts::ALL_INBOXES) {
            return Vec::new();
        }
        // a paint that is busy with the cache already: no mark this frame, no panic
        let Ok(mut cache) = self.twins.try_borrow_mut() else {
            return Vec::new();
        };
        let search = || {
            let owners: Vec<String> =
                self.messages.iter().map(|m| self.account_of_mail(&m.id)).collect();
            let rows: Vec<Row<'_>> = self
                .messages
                .iter()
                .zip(&owners)
                .map(|(m, a)| Row {
                    id: &m.id,
                    account: a,
                    from: &m.from_address,
                    subject: &m.subject,
                    received: m.received,
                })
                .collect();
            find(&rows)
        };
        cache.of(list_key(&self.messages), search, row)
    }

    /// "Also in: Work, BT" for the mark on the row
    pub(crate) fn twin_tip(&self, row: &str) -> Option<gpui::SharedString> {
        let twins = self.twins_of(row);
        if twins.is_empty() {
            return None;
        }
        Some(tr!("Also in: {twins}", twins = self.twin_names(&twins)).into())
    }

    fn twin_names(&self, twins: &[Twin]) -> String {
        // each account once, also when its copies are not next to each other
        let mut names: Vec<String> = Vec::new();
        for t in twins {
            let n = self.account_name_short(&t.account);
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names.join(", ")
    }

    /// Above a opened mail that is in a other account too: which address a reply goes
    /// out from here, and a button to the copy in the other account.
    pub(crate) fn twins_line(
        &self,
        row: &str,
        p: &crate::theme::Palette,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        use gpui::{ParentElement as _, Styled as _};
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::{Sizable as _, h_flex};
        let twins = self.twins_of(row);
        let first = twins.first()?;
        let here = self.account_name(&self.account_of_mail(row));
        let text = tr!(
            "Also in {twins}. A reply here goes out as {here}.", twins = self.twin_names(&twins), here = here);
        let to = first.row.clone();
        let open = Button::new("twin-open")
            .label(tr!("Open in {account}", account = self.account_name_short(&first.account)))
            .xsmall()
            .ghost()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_message_here(to.clone(), cx);
                cx.notify();
            }));
        Some(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .text_xs()
                .text_color(p.muted)
                .child(gpui_kit::assets::IconName::Files)
                .child(gpui::div().min_w_0().child(text))
                .child(open),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r<'a>(id: &'a str, account: &'a str, from: &'a str, subject: &'a str, at: i64) -> Row<'a> {
        Row { id, account, from, subject, received: at }
    }

    #[test]
    fn the_same_mail_in_two_accounts_is_a_twin_both_ways() {
        let rows = [
            r("a:1", "a", "desk@example.com", "RE: CHG1", 1000),
            r("b:9", "b", "Desk@Example.com", "RE: CHG1 ", 1030),
        ];
        let t = find(&rows);
        assert_eq!(t["a:1"], [Twin { row: "b:9".into(), account: "b".into() }]);
        assert_eq!(t["b:9"], [Twin { row: "a:1".into(), account: "a".into() }]);
    }

    #[test]
    fn not_a_twin() {
        let rows = [
            // the same account: two mails, no copy
            r("a:1", "a", "x@example.com", "Hi", 1000),
            r("a:2", "a", "x@example.com", "Hi", 1001),
            // too far apart: a new mail with the same subject
            r("b:1", "b", "y@example.com", "Weekly", 1000),
            r("c:1", "c", "y@example.com", "Weekly", 1000 + TWIN_WINDOW + 1),
            // other subject or no sender
            r("b:2", "b", "z@example.com", "One", 1000),
            r("c:2", "c", "z@example.com", "Two", 1000),
            r("b:3", "b", "", "Draft", 1000),
            r("c:3", "c", "", "Draft", 1000),
        ];
        assert!(find(&rows).is_empty());
    }

    #[test]
    fn three_accounts_name_both_others() {
        let rows = [
            r("a:1", "a", "x@example.com", "S", 1),
            r("b:1", "b", "x@example.com", "S", 2),
            r("c:1", "c", "x@example.com", "S", 3),
        ];
        let accounts: Vec<String> = find(&rows)["a:1"].iter().map(|t| t.account.clone()).collect();
        assert_eq!(accounts, ["b", "c"]);
    }

    #[test]
    fn a_robot_that_sends_the_same_every_minute_is_left_alone() {
        let ids: Vec<String> = (0..=MAX_GROUP).map(|i| format!("{}:{i}", i % 2)).collect();
        let rows: Vec<Row<'_>> = ids
            .iter()
            .map(|id| r(id, &id[..1], "bot@example.com", "Alert", 1000))
            .collect();
        assert!(find(&rows).is_empty());
    }

    #[test]
    fn the_cache_searches_again_only_for_a_new_list() {
        let mut c = Cache::default();
        let mut runs = 0;
        let mut search = |key| {
            c.of(key, || {
                runs += 1;
                HashMap::new()
            }, "x")
        };
        search(1);
        search(1);
        search(2);
        assert_eq!(runs, 2);
    }
}
