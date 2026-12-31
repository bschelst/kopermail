// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The open folder, the mails in the list and the ones that are selected.

use super::*;

/// The ticked mails, or without a tick the open one.
fn targets_of(ticked: &BTreeSet<String>, open: Option<&String>) -> Vec<String> {
    if ticked.is_empty() {
        open.into_iter().cloned().collect()
    } else {
        ticked.iter().cloned().collect()
    }
}

/// The action is not only about the open mail: more ticks, or one on an other mail.
fn is_bulk(ticked: &BTreeSet<String>, open: Option<&String>) -> bool {
    match ticked.len() {
        0 => false,
        1 => open.is_none_or(|id| !ticked.contains(id)),
        _ => true,
    }
}

/// The ticks that still have a row. A mail that nobody sees may not go with an action.
fn seen_ticks(ticked: &BTreeSet<String>, rows: &[MessageSummary]) -> BTreeSet<String> {
    rows.iter().filter(|m| ticked.contains(&m.id)).map(|m| m.id.clone()).collect()
}

impl Shell {
    pub fn reload_from_store(&mut self) {
        self.reload_rows();
        self.drop_hidden_ticks();
    }

    /// The found mails in the list, None: the folder again.
    pub(crate) fn show_results(&mut self, hits: Option<Vec<MessageSummary>>) {
        self.search_results = hits;
        self.drop_hidden_ticks();
    }

    fn drop_hidden_ticks(&mut self) {
        if !self.selection.is_empty() {
            self.selection = seen_ticks(&self.selection, self.visible_messages());
        }
    }

    fn reload_rows(&mut self) {
        self.empty_why = None;
        let was_open = self.new_senders_open();
        // only the inbox below has them, any other list has no such line
        self.new_senders.show(Vec::new(), false);
        // an archive folder is not in the cache, its list comes from the server
        if self.in_archive() {
            return;
        }
        // a search folder runs over all folders, it has its own list
        if self.in_search_folder() {
            self.reload_search_folder();
            return;
        }
        if self.in_local_box() {
            // Outbox and Local drafts live only here, not in the cache of a account
            self.messages = self.local_box_rows();
            self.thread_counts.clear();
            self.conv_children.clear();
            self.other_summary = None;
            return;
        }
        if self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES) {
            // the combined inbox: the folders still of the active account
            if let Ok(store) = self.store.lock() {
                self.folders = crate::folder_labels::labeled(
                    store.folders().unwrap_or_default(),
                    &self.active_id,
                    &self.settings.general.folder_labels,
                    &mut self.folder_real,
                );
                self.inbox_id = store.folder_by_rank(0).ok().flatten();
            }
            // the line of Other is from one inbox, it stayed here from the folder before
            self.other_summary = None;
            self.messages = self.all_inboxes(self.shown_limit());
            self.thread_counts.clear();
            self.conv_children.clear();
            if self.expanded_in != self.selected_folder {
                self.expanded_convs.clear();
                self.expanded_in = self.selected_folder.clone();
            }
            // conversations here too, before the count and arrow was only in a normal inbox
            let grouped = self.settings.mail.conversation_view;
            if grouped {
                self.group_all_inboxes();
            }
            let before = self.messages.len();
            self.apply_list_view();
            self.note_empty_why(before);
            if grouped && !self.expanded_convs.is_empty() {
                self.expand_all_inboxes();
            }
            return;
        }
        let Ok(store) = self.store.lock() else { return };
        self.folders = crate::folder_labels::labeled(
            store.folders().unwrap_or_default(),
            &self.active_id,
            &self.settings.general.folder_labels,
            &mut self.folder_real,
        );
        self.drafts = store.draft_proposals().unwrap_or_default();
        self.inbox_id = store.folder_by_rank(0).ok().flatten();
        self.folder_ranks = store
            .folder_ranks()
            .unwrap_or_default()
            .into_iter()
            .collect();
        if self.selected_folder.is_none() {
            self.selected_folder = self.folders.first().map(|f| f.id.clone());
        }
        let waiting = self.find_new_senders(&store);
        self.new_senders.show(waiting, was_open);
        let focus = self.list_focus();
        // on Focused: the unread of Other, for its line on top of the list
        self.other_summary = match (&self.selected_folder, focus) {
            (Some(id), store::Focus::Focused) => {
                self.other_line_of(&store, id)
            }
            _ => None,
        };
        self.messages = match &self.selected_folder {
            Some(id) => {
                // new senders are in the newest mail, the sort turns them round after
                let oldest = self.oldest_on_top() && !self.new_senders_open();
                oldest_first::rows_of(&store, id, focus, self.shown_limit(), oldest)
            }
            None => Vec::new(),
        };
        // before the conversations, else a waiting mail counts in a row of the inbox
        self.messages = self.new_senders.split(std::mem::take(&mut self.messages));
        self.thread_counts.clear();
        self.conv_children.clear();
        // open conversations are of one folder, a other folder starts closed
        if self.expanded_in != self.selected_folder {
            self.expanded_convs.clear();
            self.expanded_in = self.selected_folder.clone();
        }
        let grouped = self.settings.mail.conversation_view;
        if grouped {
            let (list, counts) =
                crate::views::group_conversations(std::mem::take(&mut self.messages));
            // also count the mails in Sent and other folders, like outlook
            let convs: Vec<String> = list
                .iter()
                .map(|m| m.conversation_id.clone())
                .filter(|c| !c.is_empty())
                .collect();
            let everywhere = store.conversation_counts(&convs).unwrap_or_default();
            self.messages = list;
            self.thread_counts = crate::views::conv::merge_counts(&counts, &everywhere);
        }
        drop(store);
        let before = self.messages.len();
        self.apply_list_view();
        self.note_empty_why(before);
        if grouped && !self.expanded_convs.is_empty() {
            // after sort and filter, so the opened mails stay right under their row
            let Ok(store) = self.store.lock() else { return };
            let (list, children) = crate::views::conv::expand_conversations(
                std::mem::take(&mut self.messages),
                &self.expanded_convs,
                |conv| {
                    let mut mails = store.conversation_newest(conv).unwrap_or_default();
                    // a mail that waits does not come in the inbox under its conversation
                    mails.retain(|m| self.new_senders_open() || self.in_this_list(m));
                    mails
                },
            );
            self.messages = list;
            self.conv_children = children;
        }
    }

    /// The chevron or count on a row: open or close that conversation in the list.
    pub(crate) fn toggle_conversation(&mut self, conv: &str, cx: &mut Context<Self>) {
        if conv.is_empty() {
            return;
        }
        self.expanded_convs = crate::views::conv::toggled(&self.expanded_convs, conv);
        self.expanded_in = self.selected_folder.clone();
        self.reload_from_store();
        cx.notify();
    }

    /// Sent and Drafts show who it goes to, not who sent it (that is me).
    pub fn list_shows_to(&self) -> bool {
        let Some(id) = &self.selected_folder else {
            return false;
        };
        matches!(self.folder_ranks.get(id), Some(1 | 2))
    }

    /// How many mails the list reads from the cache. With a sender or subject filter
    /// all of the folder, else a filter on the first page of 100 shows only a few.
    pub(crate) fn shown_limit(&self) -> u32 {
        if self.list_text_filter.is_some() || self.new_senders_open() {
            store::MAX_LIST
        } else {
            self.list_limit
        }
    }

    /// The Filter and sort menus on the loaded list.
    pub(crate) fn apply_list_view(&mut self) {
        use crate::list_view::{ListFilter, SortBy};
        if let Some(t) = &self.list_text_filter {
            self.messages.retain(|m| t.keeps(m));
        }
        if self.list_filter == ListFilter::All && self.list_sort == SortBy::Date && self.list_desc {
            return;
        }
        let me = self
            .account
            .as_ref()
            .map(|a| a.1.clone())
            .unwrap_or_default();
        let show_to = self.list_shows_to();
        self.messages = crate::list_view::apply(
            std::mem::take(&mut self.messages),
            self.list_filter,
            &me,
            self.list_sort,
            self.list_desc,
            show_to,
        );
    }

    /// Focused/Other only applies to the inbox and only with the setting on.
    pub fn list_focus(&self) -> store::Focus {
        // the new senders are one list, of both tabs
        if self.new_senders_open() {
            return store::Focus::All;
        }
        // All inboxes is an inbox too: Focused and Other there as well
        let in_inbox = (self.inbox_id.is_some() && self.selected_folder == self.inbox_id)
            || self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES);
        // an imap or pop account can have it off on its own
        let account_on = self.settings.local_mail.focus_on(&self.active_id)
            || self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES);
        if self.settings.mail.focused_inbox && account_on && in_inbox {
            self.focus_tab
        } else {
            store::Focus::All
        }
    }

    /// The messages an action is about: the multi selection, or else the opened one.
    pub fn targets(&self) -> Vec<String> {
        // the rows of Outbox and Local drafts are no server mails, no action may reach
        // the server with their ids
        if self.in_local_box() {
            return Vec::new();
        }
        targets_of(&self.selection, self.selected_message.as_ref())
    }

    /// See [`is_bulk`]: then the ways for one open mail can not be used.
    pub(crate) fn bulk(&self) -> bool {
        is_bulk(&self.selection, self.selected_message.as_ref())
    }

    /// The mail that says what a toggle does (pin, category): the open one when the
    /// action is about it, else the first ticked one.
    pub(crate) fn lead(&self) -> Option<&MessageSummary> {
        let open_counts = self
            .selected_message
            .as_ref()
            .is_some_and(|id| self.selection.is_empty() || self.selection.contains(id));
        if open_counts {
            return self.selected();
        }
        self.visible_messages().iter().find(|m| self.selection.contains(&m.id))
    }

    pub fn select_folder(&mut self, id: String) {
        self.selected_folder = Some(id);
        // a new mail open in a tab: the folder shows the mail list, like outlook
        self.compose_active = None;
        // a favorite click sets it again after this, all else lights the tree row
        self.folder_from_fav = false;
        self.selected_message = None;
        self.selection.clear();
        self.body = None;
        self.drop_rich();
        self.attachments.clear();
        self.thread.clear();
        self.list_limit = PAGE;
        // a sender or subject filter is about the mails of the folder it was set in
        self.list_text_filter = None;
        self.close_new_senders();
        // a folder click leaves the search, the box empties on the next frame
        self.leave_search_state();
        self.search_ai.clear_box = true;
        self.folder_edit = None;
        self.reload_from_store();
    }

    /// What the list shows now: search results or the selected folder.
    pub fn visible_messages(&self) -> &[MessageSummary] {
        self.search_results.as_deref().unwrap_or(&self.messages)
    }

    pub fn selected(&self) -> Option<&MessageSummary> {
        let id = self.selected_message.as_ref()?;
        // a mail of the conversation can be in another folder (Sent...): not in the list
        self.visible_messages()
            .iter()
            .find(|m| &m.id == id)
            .or_else(|| self.thread.iter().find(|m| &m.id == id))
            .or_else(|| self.outside.as_ref().filter(|m| &m.id == id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticks(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|i| (*i).to_owned()).collect()
    }

    #[test]
    fn one_tick_wins_from_the_open_mail() {
        let open = "a".to_owned();
        assert_eq!(targets_of(&ticks(&["b"]), Some(&open)), ["b"]);
        assert!(is_bulk(&ticks(&["b"]), Some(&open)));
        assert!(is_bulk(&ticks(&["b"]), None));
    }

    #[test]
    fn no_tick_or_a_tick_on_the_open_mail_is_the_open_mail() {
        let open = "a".to_owned();
        assert_eq!(targets_of(&ticks(&[]), Some(&open)), ["a"]);
        assert!(!is_bulk(&ticks(&[]), Some(&open)));
        assert_eq!(targets_of(&ticks(&["a"]), Some(&open)), ["a"]);
        assert!(!is_bulk(&ticks(&["a"]), Some(&open)));
        assert!(targets_of(&ticks(&[]), None).is_empty());
    }

    #[test]
    fn a_tick_without_a_row_is_dropped() {
        let row = |id: &str| MessageSummary { id: id.into(), ..Default::default() };
        let rows = [row("a"), row("b")];
        assert_eq!(seen_ticks(&ticks(&["b", "hidden"]), &rows), ticks(&["b"]));
        assert!(seen_ticks(&ticks(&["hidden"]), &rows).is_empty());
    }

    #[test]
    fn more_ticks_are_all_taken() {
        let open = "a".to_owned();
        assert_eq!(targets_of(&ticks(&["b", "c"]), Some(&open)), ["b", "c"]);
        assert!(is_bulk(&ticks(&["a", "b"]), Some(&open)));
    }
}
