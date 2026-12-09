// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mails open in tabs above the reading pane, like thunderbird. A tab knows only the
//! account, the id and the subject of its mail, the text comes from the cache when the
//! tab is shown. The tabs are there from two on: with one tab it is the reader as always,
//! so the list is empty or has at least two tabs. A normal click shows the mail in the
//! open tab, like a browser does.

/// at most this many tabs, the oldest one that is not open goes for a new one
pub(crate) const MAX_TABS: usize = 12;

/// One mail in a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tab {
    pub account: String,
    pub id: String,
    pub subject: String,
}

impl Tab {
    pub fn new(account: &str, id: &str, subject: &str) -> Self {
        Self {
            account: account.to_owned(),
            id: id.to_owned(),
            subject: subject.to_owned(),
        }
    }

    fn same_mail(&self, other: &Tab) -> bool {
        self.account == other.account && self.id == other.id
    }
}

#[derive(Debug, Default)]
pub(crate) struct MailTabs {
    tabs: Vec<Tab>,
    active: usize,
    /// the open mail before a right click opened the clicked one, "Open in new tab" of
    /// the menu puts that one back in its tab
    pub before_menu: Option<String>,
}

impl MailTabs {
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    /// the strip shows from two tabs on
    pub fn shown(&self) -> bool {
        self.tabs.len() >= 2
    }

    pub fn clear(&mut self) {
        self.tabs.clear();
        self.active = 0;
    }

    /// A normal click: the open tab shows this mail now. Without tabs nothing. A mail
    /// that has a other tab already gets that tab opened, the open tab keeps its mail,
    /// so one mail has never two tabs.
    pub fn follow(&mut self, tab: Tab) {
        let Some(cur) = self.tabs.get(self.active) else {
            return;
        };
        // an other account: the tabs of the old one are of no use (it is cleared on
        // a switch already, this is only for safety)
        if cur.account != tab.account {
            self.clear();
            return;
        }
        if let Some(i) = self.tabs.iter().position(|t| t.same_mail(&tab)) {
            self.active = i;
            return;
        }
        if let Some(cur) = self.tabs.get_mut(self.active) {
            *cur = tab;
        }
    }

    /// Open `new` in a tab of its own and make it the open one. `keep` is the mail that
    /// stays in the tab that was open (the first tab when there were no tabs yet). A
    /// mail that has a tab already only gets that tab opened.
    pub fn open_new(&mut self, keep: Option<Tab>, new: Tab) {
        if self.tabs.first().is_some_and(|t| t.account != new.account) {
            self.clear();
        }
        let keep = keep.filter(|k| k.account == new.account);
        if self.tabs.is_empty() {
            if let Some(k) = keep.filter(|k| !k.same_mail(&new)) {
                self.tabs.push(k);
            }
        } else if let (Some(k), Some(cur)) = (keep, self.tabs.get_mut(self.active)) {
            *cur = k;
            self.drop_copies_of_open();
        }
        if let Some(i) = self.tabs.iter().position(|t| t.same_mail(&new)) {
            self.active = i;
        } else {
            let before = self.active;
            self.tabs.push(new);
            self.active = self.tabs.len() - 1;
            self.cap(before);
        }
        self.tidy();
    }

    /// a other tab with the mail of the open tab goes, one mail has one tab
    fn drop_copies_of_open(&mut self) {
        let Some(open) = self.tabs.get(self.active).cloned() else {
            return;
        };
        let mut i = 0;
        while i < self.tabs.len() {
            if i != self.active && self.tabs[i].same_mail(&open) {
                self.tabs.remove(i);
                if i < self.active {
                    self.active -= 1;
                }
            } else {
                i += 1;
            }
        }
    }

    /// past the cap the oldest tab goes, never the new open one and not the one that
    /// was open just before
    fn cap(&mut self, mut before: usize) {
        while self.tabs.len() > MAX_TABS {
            let Some(oldest) = (0..self.tabs.len()).find(|&i| i != self.active && i != before)
            else {
                return;
            };
            self.tabs.remove(oldest);
            if oldest < self.active {
                self.active -= 1;
            }
            if oldest < before {
                before -= 1;
            }
        }
    }

    /// one tab alone is no tab: the reader shows it as always
    fn tidy(&mut self) {
        if self.tabs.len() < 2 {
            self.clear();
        }
    }

    /// Make tab `i` the open one. Gives the tab to show, none when it is not there.
    pub fn activate(&mut self, i: usize) -> Option<Tab> {
        let tab = self.tabs.get(i)?.clone();
        self.active = i;
        Some(tab)
    }

    /// Ctrl+Tab (forward) and Ctrl+Shift+Tab, round at the ends.
    pub fn step(&mut self, forward: bool) -> Option<Tab> {
        if !self.shown() {
            return None;
        }
        let n = self.tabs.len();
        let next = if forward {
            (self.active + 1) % n
        } else {
            (self.active + n - 1) % n
        };
        self.activate(next)
    }

    /// Close tab `i`. Gives the tab to show when the open one was closed: the one at
    /// its right, or at its left when it was the last.
    pub fn close(&mut self, i: usize) -> Option<Tab> {
        if i >= self.tabs.len() {
            return None;
        }
        self.tabs.remove(i);
        let was_open = i == self.active;
        if i < self.active {
            self.active -= 1;
        }
        self.after_remove(was_open)
    }

    /// The mails were deleted or moved away: their tabs close. Gives the tab to show
    /// when the open tab was one of them.
    pub fn remove_mails(&mut self, account: &str, ids: &[String]) -> Option<Tab> {
        if self.tabs.is_empty() {
            return None;
        }
        let gone = |t: &Tab| t.account == account && ids.contains(&t.id);
        let was_open = self.tabs.get(self.active).is_some_and(gone);
        // the open one moves left for every gone tab before it
        let before = self.tabs[..self.active.min(self.tabs.len())]
            .iter()
            .filter(|t| gone(t))
            .count();
        self.tabs.retain(|t| !gone(t));
        self.active -= before;
        self.after_remove(was_open)
    }

    fn after_remove(&mut self, was_open: bool) -> Option<Tab> {
        if self.tabs.is_empty() {
            self.clear();
            return None;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        let show = was_open.then(|| self.tabs[self.active].clone());
        self.tidy();
        show
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str) -> Tab {
        Tab::new("acc", id, &format!("subject {id}"))
    }

    fn ids(m: &MailTabs) -> Vec<&str> {
        m.tabs().iter().map(|t| t.id.as_str()).collect()
    }

    /// tabs a, b, c with c open
    fn three() -> MailTabs {
        let mut m = MailTabs::default();
        m.open_new(Some(t("a")), t("b"));
        m.open_new(Some(t("b")), t("c"));
        m
    }

    #[test]
    fn first_new_tab_keeps_the_open_mail() {
        let mut m = MailTabs::default();
        m.open_new(Some(t("a")), t("b"));
        assert_eq!(ids(&m), ["a", "b"]);
        assert_eq!(m.active_index(), 1);
        assert!(m.shown());
    }

    #[test]
    fn one_tab_alone_is_no_tab() {
        let mut m = MailTabs::default();
        m.open_new(None, t("a"));
        assert!(m.tabs().is_empty());
        m.open_new(Some(t("a")), t("a"));
        assert!(m.tabs().is_empty());
        assert!(!m.shown());
    }

    #[test]
    fn a_mail_with_a_tab_only_opens_that_tab() {
        let mut m = three();
        m.open_new(Some(t("c")), t("a"));
        assert_eq!(ids(&m), ["a", "b", "c"]);
        assert_eq!(m.active_index(), 0);
    }

    #[test]
    fn keep_goes_back_in_the_open_tab() {
        // a right click opened x in tab c, "Open in new tab" puts c back
        let mut m = three();
        m.follow(t("x"));
        assert_eq!(ids(&m), ["a", "b", "x"]);
        m.open_new(Some(t("c")), t("x"));
        assert_eq!(ids(&m), ["a", "b", "c", "x"]);
        assert_eq!(m.active_index(), 3);
    }

    #[test]
    fn follow_replaces_the_open_tab_only() {
        let mut m = three();
        m.activate(1);
        m.follow(t("z"));
        assert_eq!(ids(&m), ["a", "z", "c"]);
        let mut empty = MailTabs::default();
        empty.follow(t("z"));
        assert!(empty.tabs().is_empty());
    }

    #[test]
    fn follow_of_a_mail_with_a_tab_opens_that_tab() {
        let mut m = three();
        m.follow(t("a"));
        assert_eq!(ids(&m), ["a", "b", "c"]);
        assert_eq!(m.active_index(), 0);
        // the open one again: nothing changes
        m.follow(t("a"));
        assert_eq!(ids(&m), ["a", "b", "c"]);
        assert_eq!(m.active_index(), 0);
    }

    #[test]
    fn keep_drops_its_other_tab() {
        // c open, a right click opened a in it, "Open in new tab" of x with c kept
        let mut m = three();
        m.open_new(Some(t("a")), t("x"));
        assert_eq!(ids(&m), ["b", "a", "x"]);
        assert_eq!(m.active_index(), 2);
        assert_no_copies(&m);
    }

    #[test]
    fn keep_drops_its_other_tab_after_the_open_one() {
        let mut m = three();
        m.activate(0);
        m.open_new(Some(t("c")), t("x"));
        assert_eq!(ids(&m), ["c", "b", "x"]);
        assert_eq!(m.tabs()[m.active_index()].id, "x");
        assert_no_copies(&m);
    }

    #[test]
    fn keep_and_new_as_the_same_mail_give_one_tab() {
        let mut m = three();
        m.open_new(Some(t("a")), t("a"));
        assert_eq!(ids(&m), ["b", "a"]);
        assert_eq!(m.tabs()[m.active_index()].id, "a");
        assert_no_copies(&m);
    }

    #[test]
    fn keep_that_collapses_to_one_tab_ends_the_tabs() {
        let mut m = MailTabs::default();
        m.open_new(Some(t("a")), t("b"));
        // a open in tab b by a right click, then "Open in new tab" of a
        m.open_new(Some(t("a")), t("a"));
        assert!(m.tabs().is_empty());
    }

    fn assert_no_copies(m: &MailTabs) {
        for (i, a) in m.tabs().iter().enumerate() {
            for b in &m.tabs()[i + 1..] {
                assert!(!a.same_mail(b), "two tabs for {}", a.id);
            }
        }
        assert!(m.tabs().is_empty() || m.active_index() < m.tabs().len());
    }

    #[test]
    fn follow_of_an_other_account_clears() {
        let mut m = three();
        m.follow(Tab::new("other", "a", "s"));
        assert!(m.tabs().is_empty());
    }

    #[test]
    fn cap_drops_the_oldest_not_open_tab() {
        let mut m = MailTabs::default();
        m.open_new(Some(t("0")), t("1"));
        for i in 2..=MAX_TABS {
            m.open_new(None, t(&i.to_string()));
        }
        assert_eq!(m.tabs().len(), MAX_TABS);
        assert_eq!(m.tabs()[0].id, "1");
        // with the first tab open the second one goes
        m.activate(0);
        m.open_new(None, t("new"));
        assert_eq!(m.tabs().len(), MAX_TABS);
        assert_eq!(m.tabs()[0].id, "1");
        assert_eq!(m.tabs()[1].id, "3");
        assert_eq!(m.tabs()[m.active_index()].id, "new");
    }

    #[test]
    fn step_goes_round() {
        let mut m = three();
        assert_eq!(m.step(true).map(|t| t.id), Some("a".into()));
        assert_eq!(m.step(false).map(|t| t.id), Some("c".into()));
        assert_eq!(m.step(false).map(|t| t.id), Some("b".into()));
        assert_eq!(MailTabs::default().step(true), None);
    }

    #[test]
    fn close_the_open_tab_shows_its_right_neighbour() {
        let mut m = three();
        m.activate(1);
        assert_eq!(m.close(1).map(|t| t.id), Some("c".into()));
        assert_eq!(ids(&m), ["a", "c"]);
        assert_eq!(m.active_index(), 1);
    }

    #[test]
    fn close_the_last_open_tab_shows_the_left_one() {
        let mut m = three();
        assert_eq!(m.close(2).map(|t| t.id), Some("b".into()));
        assert_eq!(m.active_index(), 1);
    }

    #[test]
    fn close_an_other_tab_keeps_the_open_one() {
        let mut m = three();
        assert_eq!(m.close(0), None);
        assert_eq!(ids(&m), ["b", "c"]);
        assert_eq!(m.tabs()[m.active_index()].id, "c");
        assert_eq!(m.close(9), None);
    }

    #[test]
    fn close_down_to_one_ends_the_tabs() {
        let mut m = MailTabs::default();
        m.open_new(Some(t("a")), t("b"));
        assert_eq!(m.close(1).map(|t| t.id), Some("a".into()));
        assert!(m.tabs().is_empty());
        assert_eq!(m.active_index(), 0);
    }

    #[test]
    fn removed_mails_lose_their_tabs() {
        let mut m = three();
        m.open_new(None, t("d"));
        m.activate(2);
        // a and c go, c was open: d shows
        let gone = vec!["a".to_owned(), "c".to_owned()];
        assert_eq!(m.remove_mails("acc", &gone).map(|t| t.id), Some("d".into()));
        assert_eq!(ids(&m), ["b", "d"]);
        assert_eq!(m.active_index(), 1);
    }

    #[test]
    fn removed_mails_before_the_open_one_keep_it_open() {
        let mut m = three();
        m.open_new(None, t("d"));
        m.activate(2);
        assert_eq!(m.remove_mails("acc", &["a".to_owned()]), None);
        assert_eq!(m.tabs()[m.active_index()].id, "c");
    }

    #[test]
    fn removed_mails_of_an_other_account_stay() {
        let mut m = three();
        assert_eq!(m.remove_mails("other", &["a".to_owned()]), None);
        assert_eq!(ids(&m), ["a", "b", "c"]);
        // all gone: no tabs, nothing to show
        let all = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(m.remove_mails("acc", &all), None);
        assert!(m.tabs().is_empty());
    }
}
