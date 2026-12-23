// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Opened conversations in the list, like outlook: the other mails of a thread
//! (also the ones in Sent or other folders) right under its row, newest first.

use std::collections::{HashMap, HashSet};

use outlook_core::MessageSummary;

/// Puts under each opened conversation its other mails. `members` gives all mails of
/// a thread from the local store. Gives the new list and per added mail the id of its
/// conversation, the rows use that to draw them small and indented.
pub(crate) fn expand_conversations(
    list: Vec<MessageSummary>,
    expanded: &HashSet<String>,
    mut members: impl FnMut(&str) -> Vec<MessageSummary>,
) -> (Vec<MessageSummary>, HashMap<String, String>) {
    expand_by(
        list,
        expanded,
        |m| m.conversation_id.clone(),
        |head| members(&head.conversation_id),
    )
}

/// The same with a own key per thread: `key` of a row is what `expanded` holds and
/// what the added mails get as theirs, `members` gives the mails of the thread of a row.
pub(crate) fn expand_by(
    list: Vec<MessageSummary>,
    expanded: &HashSet<String>,
    key: impl Fn(&MessageSummary) -> String,
    mut members: impl FnMut(&MessageSummary) -> Vec<MessageSummary>,
) -> (Vec<MessageSummary>, HashMap<String, String>) {
    let mut children: HashMap<String, String> = HashMap::new();
    if expanded.is_empty() {
        return (list, children);
    }
    let shown: HashSet<String> = list.iter().map(|m| m.id.clone()).collect();
    let mut out = Vec::with_capacity(list.len());
    for head in list {
        let conv = key(&head);
        if head.conversation_id.is_empty() || !expanded.contains(&conv) {
            out.push(head);
            continue;
        }
        let mut more: Vec<MessageSummary> = members(&head)
            .into_iter()
            .filter(|m| m.conversation_id == head.conversation_id && !shown.contains(&m.id))
            .collect();
        out.push(head);
        more.sort_by_key(|m| std::cmp::Reverse(m.received));
        for m in more {
            if children.contains_key(&m.id) {
                continue;
            }
            children.insert(m.id.clone(), conv.clone());
            out.push(m);
        }
    }
    (out, children)
}

/// The count on a row: the mails in this folder or, when more, the ones over all
/// folders (my answers in Sent count too). Only threads with more than one mail.
pub(crate) fn merge_counts(
    local: &HashMap<String, usize>,
    everywhere: &HashMap<String, usize>,
) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = local.clone();
    for (id, n) in everywhere {
        let e = out.entry(id.clone()).or_default();
        *e = (*e).max(*n);
    }
    out.retain(|_, n| *n > 1);
    out
}

/// The key of a thread in the combined inbox, the same id in two accounts are two
/// threads. The separator is in no account and no id (see row_owner.rs).
pub(crate) fn thread_key(account: &str, conv: &str) -> String {
    format!("{account}\u{1f}{conv}")
}

/// What the combined inbox needs to fold its rows per thread.
pub(crate) struct Folded {
    pub list: Vec<MessageSummary>,
    /// mails per thread in the list, on `thread_key`
    pub counts: HashMap<String, usize>,
    /// per account the threads of its rows, to count them over its own folders
    pub per_account: HashMap<String, Vec<String>>,
}

/// Conversation view of the combined inbox: one row per thread of a account. The same
/// thread id in two accounts are two threads, so it is keyed on the account too.
/// `owner` gives the account of a row.
pub(crate) fn group_per_account(
    list: Vec<MessageSummary>,
    owner: impl Fn(&str) -> String,
) -> Folded {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut per_account: HashMap<String, Vec<String>> = HashMap::new();
    let mut out = Vec::with_capacity(list.len());
    for m in list {
        if m.conversation_id.is_empty() {
            out.push(m);
            continue;
        }
        let account = owner(&m.id);
        let n = counts.entry(thread_key(&account, &m.conversation_id)).or_default();
        *n += 1;
        if *n == 1 {
            per_account.entry(account).or_default().push(m.conversation_id.clone());
            out.push(m);
        }
    }
    counts.retain(|_, n| *n > 1);
    Folded { list: out, counts, per_account }
}

/// The folder name a opened mail shows, only when it is not in the shown folder.
pub(crate) fn other_folder(
    m: &MessageSummary,
    current: Option<&str>,
    folders: &[outlook_core::Folder],
) -> Option<String> {
    if m.folder_id.is_empty() || current == Some(m.folder_id.as_str()) {
        return None;
    }
    folders
        .iter()
        .find(|f| f.id == m.folder_id)
        .map(|f| f.name.clone())
}

/// Open a closed conversation, close an open one. Gives the new set.
pub(crate) fn toggled(expanded: &HashSet<String>, conv: &str) -> HashSet<String> {
    let mut out = expanded.clone();
    if !out.remove(conv) {
        out.insert(conv.to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, conv: &str, folder: &str, at: i64) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            conversation_id: conv.into(),
            folder_id: folder.into(),
            received: at,
            ..MessageSummary::default()
        }
    }

    fn store() -> Vec<MessageSummary> {
        vec![
            m("a3", "a", "inbox", 30),
            m("a1", "a", "inbox", 10),
            m("a2", "a", "sent", 20),
            m("b2", "b", "inbox", 25),
            m("b1", "b", "archive", 5),
        ]
    }

    fn members(conv: &str) -> Vec<MessageSummary> {
        store()
            .into_iter()
            .filter(|m| m.conversation_id == conv)
            .collect()
    }

    fn folded() -> Vec<MessageSummary> {
        let mut inbox: Vec<_> = store().into_iter().filter(|m| m.folder_id == "inbox").collect();
        inbox.sort_by_key(|m| std::cmp::Reverse(m.received));
        inbox.push(m("x", "", "inbox", 1));
        super::super::group_conversations(inbox).0
    }

    fn ids(list: &[MessageSummary]) -> Vec<&str> {
        list.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn closed_list_stays_as_it_is() {
        let (list, kids) = expand_conversations(folded(), &HashSet::new(), members);
        assert_eq!(ids(&list), ["a3", "b2", "x"]);
        assert!(kids.is_empty());
    }

    #[test]
    fn opened_thread_shows_its_mails_under_it_newest_first() {
        let open: HashSet<String> = ["a".to_owned()].into();
        let (list, kids) = expand_conversations(folded(), &open, members);
        // the sent answer is newer than the first mail, so it comes first
        assert_eq!(ids(&list), ["a3", "a2", "a1", "b2", "x"]);
        assert_eq!(kids.get("a2").map(String::as_str), Some("a"));
        assert_eq!(kids.get("a1").map(String::as_str), Some("a"));
        assert!(!kids.contains_key("a3"));
        assert_eq!(list[1].folder_id, "sent");
    }

    #[test]
    fn two_open_threads_and_no_doubles() {
        let open: HashSet<String> = ["a".to_owned(), "b".to_owned(), "".to_owned()].into();
        let (list, kids) = expand_conversations(folded(), &open, members);
        assert_eq!(ids(&list), ["a3", "a2", "a1", "b2", "b1", "x"]);
        assert_eq!(kids.len(), 3);
    }

    #[test]
    fn mails_of_other_threads_from_the_store_are_left_out() {
        let open: HashSet<String> = ["a".to_owned()].into();
        let (list, _) = expand_conversations(folded(), &open, |_| store());
        assert_eq!(ids(&list), ["a3", "a2", "a1", "b2", "x"]);
    }

    #[test]
    fn counts_take_the_other_folders_along() {
        let local: HashMap<String, usize> = [("a".to_owned(), 2), ("c".to_owned(), 2)].into();
        let all: HashMap<String, usize> =
            [("a".to_owned(), 3), ("b".to_owned(), 2), ("d".to_owned(), 1)].into();
        let n = merge_counts(&local, &all);
        assert_eq!(n.get("a"), Some(&3));
        assert_eq!(n.get("b"), Some(&2));
        assert_eq!(n.get("c"), Some(&2));
        assert!(!n.contains_key("d"));
    }

    #[test]
    fn folder_name_only_for_a_other_folder() {
        let folders = vec![
            outlook_core::Folder {
                id: "inbox".into(),
                name: "Inbox".into(),
                ..Default::default()
            },
            outlook_core::Folder {
                id: "sent".into(),
                name: "Sent Items".into(),
                ..Default::default()
            },
        ];
        let sent = m("a2", "a", "sent", 20);
        let inbox = m("a1", "a", "inbox", 10);
        assert_eq!(
            other_folder(&sent, Some("inbox"), &folders).as_deref(),
            Some("Sent Items")
        );
        assert_eq!(other_folder(&inbox, Some("inbox"), &folders), None);
        assert_eq!(other_folder(&m("z", "a", "gone", 1), Some("inbox"), &folders), None);
    }

    // the account is the part before the colon, like a row of a other account
    fn owner(id: &str) -> String {
        id.split_once(':').map_or("open", |(a, _)| a).to_owned()
    }

    #[test]
    fn combined_inbox_folds_per_account() {
        let list = vec![
            m("a3", "a", "inbox", 30),
            m("w:b9", "b", "inbox", 28),
            m("a1", "a", "inbox", 10),
            m("w:b2", "b", "inbox", 8),
            m("x", "", "inbox", 5),
        ];
        let f = group_per_account(list, owner);
        assert_eq!(ids(&f.list), ["a3", "w:b9", "x"]);
        assert_eq!(f.counts.get(&thread_key("open", "a")), Some(&2));
        assert_eq!(f.counts.get(&thread_key("w", "b")), Some(&2));
        assert_eq!(f.per_account.get("open").map(Vec::len), Some(1));
        assert_eq!(f.per_account.get("w"), Some(&vec!["b".to_owned()]));
    }

    #[test]
    fn same_thread_id_in_two_accounts_stays_two_threads() {
        // the first mail came in both accounts, the answer only in the open one
        let list = vec![
            m("a2", "t", "inbox", 40),
            m("a1", "t", "inbox", 30),
            m("w:a1", "t", "inbox", 30),
        ];
        let f = group_per_account(list, owner);
        assert_eq!(ids(&f.list), ["a2", "w:a1"]);
        assert_eq!(f.counts.get(&thread_key("open", "t")), Some(&2));
        assert!(!f.counts.contains_key(&thread_key("w", "t")));
    }

    #[test]
    fn opened_thread_of_one_account_leaves_the_other_closed() {
        let list = vec![m("a2", "t", "inbox", 40), m("w:a1", "t", "inbox", 30)];
        let open: HashSet<String> = [thread_key("open", "t")].into();
        let (out, kids) = expand_by(
            list,
            &open,
            |r| thread_key(&owner(&r.id), &r.conversation_id),
            |head| match owner(&head.id).as_str() {
                "open" => vec![m("a2", "t", "inbox", 40), m("a1", "t", "sent", 35)],
                _ => vec![m("w:a1", "t", "inbox", 30), m("w:a0", "t", "sent", 20)],
            },
        );
        assert_eq!(ids(&out), ["a2", "a1", "w:a1"]);
        assert_eq!(kids.get("a1"), Some(&thread_key("open", "t")));
        assert!(!kids.contains_key("w:a0"));
    }

    #[test]
    fn toggle_opens_and_closes() {
        let one = toggled(&HashSet::new(), "a");
        assert!(one.contains("a"));
        let none = toggled(&one, "a");
        assert!(none.is_empty());
        assert!(one.contains("a"));
    }
}
