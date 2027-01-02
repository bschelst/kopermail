// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Filter and sort of the message list, like the Filter and "By date" menus of outlook
//! on the web. Works on the mails the list has loaded (Load older mail gives more).

use lang::{tr, trc};
use outlook_core::MessageSummary;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListFilter {
    #[default]
    All,
    Unread,
    Flagged,
    ToMe,
    Files,
    Mentions,
    Invites,
}

impl ListFilter {
    pub const ALL: [ListFilter; 7] = [
        Self::All,
        Self::Unread,
        Self::Flagged,
        Self::ToMe,
        Self::Files,
        Self::Mentions,
        Self::Invites,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("All"),
            Self::Unread => tr!("Unread"),
            Self::Flagged => tr!("Flagged"),
            Self::ToMe => tr!("To me"),
            Self::Files => tr!("Has files"),
            Self::Mentions => tr!("Mentions me"),
            Self::Invites => tr!("Has calendar invites"),
        }
    }

    pub fn icon(self) -> gpui_kit::assets::IconName {
        use gpui_kit::assets::IconName;
        match self {
            Self::All => IconName::Mail,
            Self::Unread => IconName::MailBadge,
            Self::Flagged => IconName::Flag,
            Self::ToMe => IconName::Send,
            Self::Files => IconName::Paperclip,
            Self::Mentions => IconName::AtSign,
            Self::Invites => IconName::Calendar,
        }
    }

    fn keeps(self, m: &MessageSummary, me: &str) -> bool {
        match self {
            Self::All => true,
            Self::Unread => !m.is_read,
            Self::Flagged => m.flagged,
            Self::ToMe => !me.is_empty() && m.to.to_lowercase().contains(me),
            Self::Files => m.has_attachments,
            Self::Mentions => m.mentioned,
            Self::Invites => m.invite,
        }
    }
}

/// the filter button shows this much of the address or subject
const LABEL_MAX: usize = 18;

/// Only the mails of one sender or one subject, from the right click or the Filter
/// menu. On top of the filter above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextFilter {
    /// the address of the sender, in lower case
    From(String),
    /// the subject without Re: and Fw:, in lower case
    Subject(String),
}

impl TextFilter {
    /// From the address of a mail; None when it has none.
    pub fn from_sender(m: &MessageSummary) -> Option<Self> {
        let a = m.from_address.trim().to_lowercase();
        (!a.is_empty()).then_some(Self::From(a))
    }

    /// From the subject of a mail, a reply has the same one; None when it is empty.
    pub fn from_subject(m: &MessageSummary) -> Option<Self> {
        let s = bare_subject(&m.subject);
        (!s.trim().is_empty()).then_some(Self::Subject(s))
    }

    pub fn keeps(&self, m: &MessageSummary) -> bool {
        match self {
            Self::From(a) => m.from_address.trim().eq_ignore_ascii_case(a),
            Self::Subject(s) => bare_subject(&m.subject) == *s,
        }
    }

    /// The address or the subject it looks for.
    pub fn value(&self) -> &str {
        match self {
            Self::From(v) | Self::Subject(v) => v,
        }
    }

    /// For the Filter button, short.
    pub fn label(&self) -> String {
        let what = match self {
            Self::From(_) => tr!("From"),
            Self::Subject(_) => tr!("Subject"),
        };
        let v = self.value();
        // short: a long address pushed the folder name out of the title row
        let cut: String = v.chars().take(LABEL_MAX).collect();
        let more = if v.chars().count() > LABEL_MAX { "…" } else { "" };
        format!("{what}: {cut}{more}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Date,
    From,
    Subject,
    Importance,
    Flag,
    Files,
    Size,
    Categories,
}

impl SortBy {
    pub const ALL: [SortBy; 8] = [
        Self::Date,
        Self::From,
        Self::Subject,
        Self::Categories,
        Self::Size,
        Self::Importance,
        Self::Flag,
        Self::Files,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Date => tr!("Date"),
            Self::From => tr!("From"),
            Self::Subject => tr!("Subject"),
            Self::Importance => tr!("Importance"),
            Self::Flag => tr!("Flag status"),
            Self::Files => tr!("Attachments"),
            Self::Size => tr!("Size"),
            Self::Categories => tr!("Categories"),
        }
    }
}

/// The names of "Ann <a@x>; Bob <b@x>": "Ann; Bob" (an address when there is no name).
pub fn names_of(to: &str) -> String {
    to.split("; ")
        .map(|r| match r.find(" <") {
            Some(i) if i > 0 => &r[..i],
            _ => r.trim_matches(['<', '>']),
        })
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// A subject without Re:, Fw: and the like, for sorting and grouping.
fn bare_subject(s: &str) -> String {
    subject_without_prefixes(s).to_lowercase()
}

/// The subject without the Re:, Fw:, Aw: ... in front, case kept.
pub(crate) fn subject_without_prefixes(s: &str) -> &str {
    let mut t = s.trim();
    loop {
        let cut = [
            "re:", "fw:", "fwd:", "aw:", "wg:", "tr:", "antw:", "doorst:",
        ]
        .iter()
        .find(|p| {
            t.get(..p.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(p))
        })
        .map(|p| p.len());
        match cut {
            Some(n) => t = t[n..].trim_start(),
            None => return t,
        }
    }
}

/// The name of a draft that goes to nobody yet, the outbox says it also like this.
pub(crate) fn no_recipients() -> &'static str {
    tr!("(no recipients)")
}

/// Who a row shows in stead of the sender, None when it shows the sender.
fn shown_recipient(m: &MessageSummary, show_to: bool) -> Option<String> {
    // "<>" gives no name, then the sender is still better
    (show_to || m.from.trim().is_empty())
        .then(|| names_of(&m.to))
        .filter(|to| !to.is_empty())
}

/// The name on a row: in Sent and Drafts that is To. A draft has often no sender
/// yet, then also To, before such a row had a empty circle and no name at all.
pub fn row_name(m: &MessageSummary, show_to: bool) -> String {
    let name = shown_recipient(m, show_to).unwrap_or_else(|| m.from.trim().to_string());
    if name.is_empty() && m.is_draft { no_recipients().to_owned() } else { name }
}

/// The address the picture of a row is of. In Sent the row shows who it went to, the
/// photo of the sender (yourself) does not belong there: None, then the initials.
pub fn face_address(m: &MessageSummary, show_to: bool) -> Option<&str> {
    shown_recipient(m, show_to).is_none().then_some(m.from_address.as_str())
}

/// Is `open` an other mail of the same conversation as this row? `thread` is the one of the
/// open mail.
pub fn in_thread_with(row: &MessageSummary, thread: &[MessageSummary], open: Option<&str>) -> bool {
    let has = |id: &str| thread.iter().any(|t| t.id == id);
    open.is_some_and(|id| id != row.id && has(id) && has(&row.id))
}

/// The row of the open mail, else the first row of its conversation.
pub fn row_of_open(list: &[MessageSummary], thread: &[MessageSummary], open: &str) -> Option<usize> {
    list.iter()
        .position(|m| m.id == open)
        .or_else(|| list.iter().position(|m| in_thread_with(m, thread, Some(open))))
}

/// Shift with a arrow: `from` is the open row, `end` where the picking was, `delta` how
/// far it goes. Gives the new end and the rows that are picked.
pub fn pick_rows(from: usize, end: Option<usize>, delta: isize, len: usize) -> (usize, std::ops::RangeInclusive<usize>) {
    let to = end.unwrap_or(from).saturating_add_signed(delta).min(len.saturating_sub(1));
    (to, from.min(to)..=from.max(to))
}

/// The row where the last picking stopped, to go on from there. Only when just the rows
/// from the open one to there are picked: after Escape, Ctrl+A or a click on a check box
/// it is a other selection, and the next pick starts at the open one again.
pub fn pick_end_row(
    ids: &[&str],
    from: usize,
    end: Option<&str>,
    picked: &std::collections::BTreeSet<String>,
) -> Option<usize> {
    let end = ids.iter().position(|id| Some(*id) == end)?;
    let rows = ids.get(from.min(end)..=from.max(end))?;
    (rows.len() == picked.len() && rows.iter().all(|id| picked.contains(*id))).then_some(end)
}

/// The name a row is sorted on for From, the same one as the row shows.
fn who(m: &MessageSummary, show_to: bool) -> String {
    row_name(m, show_to).to_lowercase()
}

/// Filter, then sort. Newest first or A first is `desc` for dates, `!desc` for text.
pub fn apply(
    list: Vec<MessageSummary>,
    filter: ListFilter,
    me: &str,
    sort: SortBy,
    desc: bool,
    show_to: bool,
) -> Vec<MessageSummary> {
    let me = me.to_lowercase();
    let mut out: Vec<MessageSummary> = list.into_iter().filter(|m| filter.keeps(m, &me)).collect();
    // pinned stay on top, like the store gives them; inside a key the newest first
    let by_date = |a: &MessageSummary, b: &MessageSummary| b.received.cmp(&a.received);
    out.sort_by(|a, b| {
        let key = match sort {
            SortBy::Date => a.received.cmp(&b.received).reverse(),
            SortBy::From => who(a, show_to).cmp(&who(b, show_to)),
            SortBy::Subject => bare_subject(&a.subject).cmp(&bare_subject(&b.subject)),
            SortBy::Importance => b.high_importance.cmp(&a.high_importance),
            SortBy::Flag => b.flagged.cmp(&a.flagged),
            SortBy::Files => b.has_attachments.cmp(&a.has_attachments),
            // the biggest first, like outlook
            SortBy::Size => b.size.cmp(&a.size),
            SortBy::Categories => category_key(a).cmp(&category_key(b)),
        };
        // the default way of each: newest first, A first, the marked ones first
        let key = if desc { key } else { key.reverse() };
        b.pinned
            .cmp(&a.pinned)
            .then(key)
            .then_with(|| by_date(a, b))
    });
    out
}

/// The group header of a row when the list is not sorted by date.
pub fn group_of(m: &MessageSummary, sort: SortBy, show_to: bool) -> String {
    match sort {
        SortBy::Date => String::new(),
        SortBy::From => {
            let w = row_name(m, show_to);
            if w.is_empty() { "(nobody)".into() } else { w }
        }
        SortBy::Subject => bare_subject(&m.subject)
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| tr!("(no subject)").into()),
        SortBy::Importance => if m.high_importance { tr!("High") } else { trc!("importance|Normal") }.into(),
        SortBy::Flag => if m.flagged { tr!("Flagged") } else { tr!("Not flagged") }.into(),
        SortBy::Files => if m.has_attachments {
            tr!("With files")
        } else {
            tr!("Without files")
        }
        .into(),
        SortBy::Size => size_group(m.size).into(),
        SortBy::Categories => m
            .categories
            .first()
            .cloned()
            .unwrap_or_else(|| "(none)".into()),
    }
}

/// Mails with a category first, A to Z on the first one, like outlook does it.
fn category_key(m: &MessageSummary) -> (bool, String) {
    (
        m.categories.is_empty(),
        m.categories
            .first()
            .map(|c| c.to_lowercase())
            .unwrap_or_default(),
    )
}

/// The size groups outlook uses.
fn size_group(bytes: u64) -> &'static str {
    const KB: u64 = 1024;
    match bytes {
        0 => tr!("Size unknown"),
        b if b < 10 * KB => tr!("Tiny (< 10 KB)"),
        b if b < 25 * KB => tr!("Small (10 - 25 KB)"),
        b if b < 100 * KB => tr!("Medium (25 - 100 KB)"),
        b if b < 500 * KB => tr!("Large (100 - 500 KB)"),
        b if b < 1024 * KB => tr!("Very large (500 KB - 1 MB)"),
        b if b < 5 * 1024 * KB => tr!("Huge (1 - 5 MB)"),
        _ => tr!("Enormous (> 5 MB)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, from: &str, subject: &str, received: i64) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            from: from.into(),
            subject: subject.into(),
            received,
            ..MessageSummary::default()
        }
    }

    #[test]
    fn a_row_knows_when_a_mail_of_its_conversation_is_open() {
        let (new, old, other) = (m("a", "", "", 2), m("b", "", "", 1), m("c", "", "", 3));
        let thread = [old, new.clone()];
        assert!(in_thread_with(&new, &thread, Some("b")));
        // its own mail is the normal mark, and a mail of an other conversation is none
        assert!(!in_thread_with(&new, &thread, Some("a")));
        assert!(!in_thread_with(&other, &thread, Some("b")));
        // a old conversation stays known after the mail was closed
        assert!(!in_thread_with(&new, &thread, None));
        assert!(!in_thread_with(&new, &thread, Some("c")));
        // its own row goes first (the list shows every mail on its own), then the conversation
        let list = [other.clone(), new.clone(), thread[0].clone()];
        assert_eq!(row_of_open(&list, &thread, "b"), Some(2));
        assert_eq!(row_of_open(&list[..2], &thread, "b"), Some(1));
        assert_eq!(row_of_open(&list[..1], &thread, "b"), None);
    }

    #[test]
    fn shift_and_the_arrows_pick_more_and_less() {
        assert_eq!(pick_rows(3, None, -1, 9), (2, 2..=3));
        assert_eq!(pick_rows(3, Some(2), -1, 9), (1, 1..=3));
        // back: less, and over the open one to the other side
        assert_eq!(pick_rows(3, Some(1), 1, 9), (2, 2..=3));
        assert_eq!(pick_rows(3, Some(2), 1, 9), (3, 3..=3));
        assert_eq!(pick_rows(3, Some(3), 1, 9), (4, 3..=4));
        // it stops at both ends
        assert_eq!(pick_rows(3, Some(0), -1, 9), (0, 0..=3));
        assert_eq!(pick_rows(3, None, 9, 9), (8, 3..=8));
    }

    #[test]
    fn picking_goes_on_only_while_its_own_rows_are_picked() {
        let ids = ["a", "b", "c", "d", "e"];
        let set = |s: &[&str]| s.iter().map(|x| x.to_string()).collect();
        assert_eq!(pick_end_row(&ids, 2, Some("d"), &set(&["c", "d"])), Some(3));
        assert_eq!(pick_end_row(&ids, 2, Some("a"), &set(&["a", "b", "c"])), Some(0));
        // Escape, then Ctrl+A: d is picked again but not by the arrows
        assert_eq!(pick_end_row(&ids, 2, Some("d"), &set(&[])), None);
        assert_eq!(pick_end_row(&ids, 2, Some("d"), &set(&ids)), None);
        // one more or a other one with ctrl and a click
        assert_eq!(pick_end_row(&ids, 2, Some("d"), &set(&["a", "d"])), None);
        // its row is gone, or its group was closed
        assert_eq!(pick_end_row(&ids, 2, Some("x"), &set(&["c", "x"])), None);
        assert_eq!(pick_end_row(&ids, 2, None, &set(&[])), None);
        assert_eq!(pick_end_row(&[], 0, Some("a"), &set(&["a"])), None);
    }

    #[test]
    fn the_picture_is_of_the_name_on_the_row() {
        let mail = MessageSummary {
            from_address: "ann@example.com".into(),
            to: "Bob <bob@example.com>".into(),
            ..m("x", " Ann ", "", 0)
        };
        assert_eq!(face_address(&mail, false), Some("ann@example.com"));
        // Sent shows Bob: not the photo of Ann next to it
        assert_eq!(face_address(&mail, true), None);
        // an other person with the same name is still not Ann
        let same = MessageSummary { to: "Ann <other@example.com>".into(), ..mail.clone() };
        assert_eq!(face_address(&same, true), None);
        // nobody in To: the row shows Ann, so her photo too
        let nobody = MessageSummary { to: "<>".into(), ..mail };
        assert_eq!(face_address(&nobody, true), Some("ann@example.com"));
    }

    #[test]
    fn a_draft_without_sender_shows_who_it_goes_to() {
        let mail = |from: &str, to: &str| MessageSummary { to: to.into(), ..m("x", from, "", 0) };
        assert_eq!(row_name(&mail("", "Shane Smith <s@x.com>"), false), "Shane Smith");
        assert_eq!(row_name(&mail("  ", "A <a@x>; B <b@x>"), false), "A; B");
        assert_eq!(row_name(&mail("Bart", "Shane <s@x.com>"), false), "Bart");
        assert_eq!(row_name(&mail("Bart", "Shane <s@x.com>"), true), "Shane");
        assert_eq!(row_name(&mail("Bart", ""), true), "Bart");
        assert_eq!(row_name(&mail("Bart", "<>"), true), "Bart");
        assert_eq!(row_name(&mail("", ""), false), "");
        // a draft to nobody says that, one with a name keeps it
        let draft = |from: &str| MessageSummary { is_draft: true, ..mail(from, "") };
        assert_eq!(row_name(&draft(""), true), no_recipients());
        assert_eq!(row_name(&draft("Bart"), true), "Bart");
        // the group header says the same as the row
        assert_eq!(group_of(&mail("", "Shane <s@x.com>"), SortBy::From, false), "Shane");
    }

    #[test]
    fn filter_and_sort() {
        let mut a = m("a", "Zoe", "Re: Lunch", 3);
        a.is_read = true;
        a.to = "Me <me@x.com>".into();
        let b = m("b", "Ann", "Budget", 1);
        let mut c = m("c", "Bob", "Fw: apples", 2);
        c.flagged = true;
        let list = vec![a, b, c];
        let ids = |l: &[MessageSummary]| l.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let by_date = apply(list.clone(), ListFilter::All, "", SortBy::Date, true, false);
        assert_eq!(ids(&by_date), ["a", "c", "b"]);
        let oldest = apply(
            list.clone(),
            ListFilter::All,
            "",
            SortBy::Date,
            false,
            false,
        );
        assert_eq!(ids(&oldest), ["b", "c", "a"]);
        let by_from = apply(list.clone(), ListFilter::All, "", SortBy::From, true, false);
        assert_eq!(ids(&by_from), ["b", "c", "a"]);
        let by_subject = apply(
            list.clone(),
            ListFilter::All,
            "",
            SortBy::Subject,
            true,
            false,
        );
        assert_eq!(
            ids(&by_subject),
            ["c", "b", "a"],
            "Re: and Fw: do not count"
        );
        assert_eq!(
            ids(&apply(
                list.clone(),
                ListFilter::Unread,
                "",
                SortBy::Date,
                true,
                false
            )),
            ["c", "b"]
        );
        assert_eq!(
            ids(&apply(
                list.clone(),
                ListFilter::Flagged,
                "",
                SortBy::Date,
                true,
                false
            )),
            ["c"]
        );
        assert_eq!(
            ids(&apply(
                list.clone(),
                ListFilter::ToMe,
                "ME@x.com",
                SortBy::Date,
                true,
                false
            )),
            ["a"]
        );
        assert!(apply(list, ListFilter::ToMe, "", SortBy::Date, true, false).is_empty());
    }

    #[test]
    fn categories_sort_and_group() {
        let mut a = m("a", "x", "x", 1);
        a.categories = vec!["Work".into()];
        let b = m("b", "x", "x", 2);
        let mut c = m("c", "x", "x", 3);
        c.categories = vec!["blue".into()];
        let list = vec![a.clone(), b.clone(), c];
        let ids = |l: &[MessageSummary]| l.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let out = apply(list, ListFilter::All, "", SortBy::Categories, true, false);
        assert_eq!(ids(&out), ["c", "a", "b"], "the ones without at the end");
        assert_eq!(group_of(&a, SortBy::Categories, false), "Work");
        assert_eq!(group_of(&b, SortBy::Categories, false), "(none)");
    }

    #[test]
    fn names_without_addresses() {
        assert_eq!(names_of("Ann <a@x.com>; b@x.com"), "Ann; b@x.com");
        assert_eq!(names_of(""), "");
        let mut s = m("s", "Me", "x", 1);
        s.to = "Ann <a@x.com>".into();
        assert_eq!(group_of(&s, SortBy::From, true), "Ann");
        assert_eq!(group_of(&s, SortBy::From, false), "Me");
    }
}
