// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! When an account syncs by itself: the general interval, the one of its group, and
//! the quick look at the inbox in between. Plain functions, the timer in the app asks them.

use crate::{AccountGroups, AccountKind, Settings};

/// the minutes Sync by itself offers, 0 = only by hand
pub const SYNC_CHOICES: [u32; 5] = [0, 5, 15, 30, 60];
/// the minutes the inbox check offers, 0 = off
pub const INBOX_CHECK_CHOICES: [u32; 4] = [0, 1, 2, 3];

/// A value from a hand edited file on the nearest choice that is not shorter
/// (so a typo never makes the server busier), above the last one: the last one.
pub fn snap_sync(mins: u32) -> u32 {
    if mins == 0 {
        return 0;
    }
    SYNC_CHOICES
        .iter()
        .copied()
        .find(|c| *c >= mins)
        .unwrap_or(SYNC_CHOICES[SYNC_CHOICES.len() - 1])
}

/// The inbox check choices that fit under a full interval: always shorter than it.
/// A full sync that is off (only by hand) gets no inbox check either.
pub fn fast_choices(full: u32) -> Vec<u32> {
    INBOX_CHECK_CHOICES
        .iter()
        .copied()
        .filter(|c| *c == 0 || (full > 0 && *c < full))
        .collect()
}

/// The biggest allowed inbox check that is not longer then `fast`, 0 when none fits.
pub fn clamp_fast(fast: u32, full: u32) -> u32 {
    fast_choices(full)
        .into_iter()
        .filter(|c| *c <= fast)
        .max()
        .unwrap_or(0)
}

impl AccountGroups {
    /// Minutes between full syncs of an account: its group, or the general setting.
    pub fn sync_every_of(&self, account: &str, general: u32) -> u32 {
        self.group_of(account)
            .and_then(|g| g.sync_every_mins)
            .unwrap_or(general)
    }

    /// The longest full interval anywhere: the inbox check may be shorter then that.
    pub fn longest_sync(&self, general: u32) -> u32 {
        self.groups
            .iter()
            .map(|g| g.sync_every_mins.unwrap_or(general))
            .chain(std::iter::once(general))
            .max()
            .unwrap_or(general)
    }
}

impl Settings {
    /// May more be fetched for this kind of account then what is on screen. Personal,
    /// imap and pop accounts: always, there is no company that watches it.
    pub fn fetches_ahead(&self, kind: &AccountKind) -> bool {
        self.mail.fetch_ahead || !matches!(kind, AccountKind::Microsoft | AccountKind::Shared { .. })
    }

    /// Minutes between full syncs of this account, 0 = only by hand.
    pub fn sync_every_of(&self, account: &str) -> u32 {
        self.account_groups
            .sync_every_of(account, self.mail.sync_every_mins)
    }

    /// Minutes between inbox checks of this account, 0 = none. Always shorter then its
    /// full interval, so in a group that syncs less often it can be off.
    pub fn inbox_check_of(&self, account: &str) -> u32 {
        clamp_fast(self.mail.inbox_check_mins, self.sync_every_of(account))
    }

    /// The inbox check choices the settings page shows now.
    pub fn inbox_check_choices(&self) -> Vec<u32> {
        fast_choices(
            self.account_groups
                .longest_sync(self.mail.sync_every_mins),
        )
    }

    /// Group intervals on the choices, the inbox check under the longest interval.
    pub(crate) fn with_clean_sync(mut self) -> Self {
        for g in &mut self.account_groups.groups {
            g.sync_every_mins = g.sync_every_mins.map(snap_sync);
        }
        let fast = *INBOX_CHECK_CHOICES
            .iter()
            .filter(|c| **c <= self.mail.inbox_check_mins)
            .max()
            .unwrap_or(&0);
        let longest = self
            .account_groups
            .longest_sync(self.mail.sync_every_mins);
        self.mail.inbox_check_mins = clamp_fast(fast, longest);
        self
    }
}

/// Is a full sync due after `elapsed` minutes, with `every` minutes between them.
pub fn full_due(elapsed: u32, every: u32) -> bool {
    every > 0 && elapsed >= every
}

/// Is an inbox check due in minute `minute` of the session (counts from 1).
pub fn fast_due(minute: u64, every: u32) -> bool {
    every > 0 && minute.is_multiple_of(u64::from(every))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_groups(general: u32, fast: u32, work: Option<u32>) -> Settings {
        let mut s = Settings::default();
        let (g, id) = s.account_groups.with_new_group("Work");
        let id = id.unwrap();
        let mut g = g.with_member("s1", Some(&id));
        g.groups[0].sync_every_mins = work;
        s.account_groups = g;
        s.mail.sync_every_mins = general;
        s.mail.inbox_check_mins = fast;
        s
    }

    #[test]
    fn snap_goes_up_to_a_choice() {
        assert_eq!(snap_sync(0), 0);
        assert_eq!(snap_sync(1), 5);
        assert_eq!(snap_sync(5), 5);
        assert_eq!(snap_sync(16), 30);
        assert_eq!(snap_sync(61), 60);
        assert_eq!(snap_sync(u32::MAX), 60);
    }

    #[test]
    fn fast_choices_stay_under_the_full_interval() {
        assert_eq!(fast_choices(0), vec![0]);
        assert_eq!(fast_choices(1), vec![0]);
        assert_eq!(fast_choices(2), vec![0, 1]);
        assert_eq!(fast_choices(3), vec![0, 1, 2]);
        assert_eq!(fast_choices(5), vec![0, 1, 2, 3]);
        assert_eq!(fast_choices(60), vec![0, 1, 2, 3]);
    }

    #[test]
    fn clamp_takes_the_biggest_that_fits() {
        assert_eq!(clamp_fast(3, 5), 3);
        assert_eq!(clamp_fast(3, 3), 2);
        assert_eq!(clamp_fast(3, 2), 1);
        assert_eq!(clamp_fast(3, 0), 0);
        assert_eq!(clamp_fast(0, 60), 0);
        assert_eq!(clamp_fast(99, 60), 3);
    }

    #[test]
    fn account_follows_its_group_or_the_general_one() {
        let s = with_groups(15, 2, Some(60));
        assert_eq!(s.sync_every_of("s1"), 60);
        assert_eq!(s.sync_every_of("primary"), 15);
        let s = with_groups(15, 2, None);
        assert_eq!(s.sync_every_of("s1"), 15);
    }

    #[test]
    fn group_off_means_no_inbox_check() {
        let s = with_groups(15, 2, Some(0));
        assert_eq!(s.sync_every_of("s1"), 0);
        assert_eq!(s.inbox_check_of("s1"), 0);
        assert_eq!(s.inbox_check_of("primary"), 2);
    }

    #[test]
    fn choices_follow_the_longest_interval() {
        // general off, but a group syncs: the check stays possible for that group
        let s = with_groups(0, 0, Some(15));
        assert_eq!(s.inbox_check_choices(), vec![0, 1, 2, 3]);
        let s = with_groups(0, 0, None);
        assert_eq!(s.inbox_check_choices(), vec![0]);
    }

    #[test]
    fn sanitize_clamps_and_snaps() {
        // general turned off without groups: the inbox check goes off too
        let mut s = Settings::default();
        s.mail.sync_every_mins = 0;
        s.mail.inbox_check_mins = 3;
        assert_eq!(s.sanitized().mail.inbox_check_mins, 0);
        // a short general interval from a hand edit: check under it
        let mut s = Settings::default();
        s.mail.sync_every_mins = 2;
        s.mail.inbox_check_mins = 3;
        assert_eq!(s.sanitized().mail.inbox_check_mins, 1);
        // odd values on the choices
        let mut s = with_groups(5, 7, Some(7));
        s.accounts.clear();
        let s = s.with_clean_sync();
        assert_eq!(s.account_groups.groups[0].sync_every_mins, Some(15));
        assert_eq!(s.mail.inbox_check_mins, 3);
    }

    #[test]
    fn sanitize_drops_unknown_groups_with_their_interval() {
        let mut s = with_groups(5, 2, Some(30));
        s.account_groups.groups[0].id = "bad id!".into();
        let s = s.sanitized();
        assert!(s.account_groups.groups.is_empty());
        assert_eq!(s.sync_every_of("s1"), 5);
    }

    #[test]
    fn due_rules() {
        assert!(!full_due(4, 5));
        assert!(full_due(5, 5));
        assert!(!full_due(100, 0));
        assert!(fast_due(2, 2));
        assert!(!fast_due(3, 2));
        assert!(!fast_due(3, 0));
    }
}
