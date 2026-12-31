// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The main window: toolbar, three resizable panes, status bar.

mod archive_pane;
mod pst_dialog;
mod mbox_card;
mod pst_pane;
pub(crate) mod avatar;
pub(crate) mod boxtext;
pub(crate) mod conv;
pub(crate) mod drag;
pub(crate) mod find;
pub(crate) mod folders;
mod group_pane;
mod folder_filter;
pub(crate) mod folder_pick;
pub(crate) mod people_fit;
pub(crate) mod sender;
pub(crate) mod link_unwrap;
pub(crate) mod stats_card;
pub(crate) mod preview_text;
pub(crate) mod drag_scroll;
pub(crate) mod global_search;
pub(crate) mod jump;
pub(crate) mod key_pane;
pub(crate) mod jump_view;
pub(crate) mod list;
mod start_anim;
pub(crate) mod list_columns;
pub(crate) mod empty_why;
pub(crate) mod folder_rights;
pub(crate) mod folder_tabs;
mod list_header;
pub(crate) mod menu_stats;
pub(crate) mod menu_guard;
pub(crate) mod mail_pictures;
mod mail_tab_bar;
mod native_page;
mod page_ribbon;
pub(crate) mod pane_grip;
mod thread_keys;
mod rail;
pub(crate) mod plain_select;
pub(crate) mod reader;
mod reader_head;
mod reactions_line;
pub(crate) mod reader_subject;
mod rich;
mod row_menu;
pub(crate) mod search_folder_dialog;
mod search_folder_pane;
mod search_box;
pub(crate) mod translated;
mod search_hints;
pub(crate) mod selection;
pub(crate) mod shell;
pub(crate) mod sign_in_banner;
pub(crate) mod status_accounts;
pub(crate) mod status_log;
pub(crate) mod thumbs;
mod toolbar;

pub(crate) use folders::{ACCOUNT_PALETTE, path_in, tree as folder_tree};
pub(crate) use reader::{full_date, full_date_sent};
pub(crate) use shell::logo;
pub use toolbar::MainTab;

use std::collections::HashMap;

use outlook_core::MessageSummary;

/// Conversation view: one row per thread, the first one seen (pinned or newest) stays.
/// Also gives how many messages each thread has in this list.
pub(crate) fn group_conversations(
    list: Vec<MessageSummary>,
) -> (Vec<MessageSummary>, HashMap<String, usize>) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for m in &list {
        if !m.conversation_id.is_empty() {
            *counts.entry(m.conversation_id.clone()).or_default() += 1;
        }
    }
    let mut seen = std::collections::HashSet::new();
    let grouped = list
        .into_iter()
        .filter(|m| m.conversation_id.is_empty() || seen.insert(m.conversation_id.clone()))
        .collect();
    counts.retain(|_, n| *n > 1);
    (grouped, counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_fold_into_their_newest() {
        let m = |id: &str, conv: &str| MessageSummary {
            id: id.into(),
            conversation_id: conv.into(),
            ..MessageSummary::default()
        };
        let (list, counts) =
            group_conversations(vec![m("3", "a"), m("2", ""), m("1", "a"), m("0", "b")]);
        let ids: Vec<_> = list.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["3", "2", "0"]);
        assert_eq!(counts.get("a"), Some(&2));
        assert!(!counts.contains_key("b"));
    }
}
