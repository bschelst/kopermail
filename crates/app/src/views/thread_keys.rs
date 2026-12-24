// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The conversation under the open mail with the keyboard: up, down, the page keys, Home
//! and End go through its mails after a click in it.

use gpui::Context;
use outlook_core::MessageSummary;

use crate::state::{Shell, View};

/// The first frame of the panel does not know yet how low it has to be, all mails fit then
/// and nothing scrolls. The one after it has the real height.
const SHOW_FRAMES: u8 = 2;

/// The places of the mails as they show, the newest on top.
pub(super) fn newest_first(thread: &[MessageSummary]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..thread.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(thread[i].received));
    order
}

/// The row to go to from `at`, it stops at the first and the last one.
fn row_after(at: Option<usize>, delta: isize, len: usize) -> usize {
    at.map_or(0, |i| i.saturating_add_signed(delta).min(len.saturating_sub(1)))
}

/// How far a key goes, `page` rows fit in the panel. None: not a key of this list.
fn key_delta(key: &str, page: isize, len: isize) -> Option<isize> {
    match key {
        "pagedown" => Some(page),
        "pageup" => Some(-page),
        "home" => Some(-len),
        "end" => Some(len),
        _ => None,
    }
}

/// Is the open mail one of these? After a delete, a snooze or an other tab no mail is
/// open while the old conversation is still known, the keys may not go there.
fn has_open(thread: &[MessageSummary], open: Option<&str>) -> bool {
    open.is_some_and(|id| thread.iter().any(|m| m.id == id))
}

impl Shell {
    pub(crate) fn thread_has_keys(&self) -> bool {
        self.keys_on_thread
            && self.view == View::Mail
            // without a reading pane the conversation is not on screen
            && self.settings.mail.reading_pane != settings::ReadingPane::Off
            && has_open(&self.thread, self.selected_message.as_deref())
    }

    /// A mail of the conversation, the keys stay there.
    pub(crate) fn open_from_thread(&mut self, id: String, cx: &mut Context<Self>) {
        self.open_message(id, cx);
        (self.keys_on_list, self.keys_on_thread) = (false, true);
        cx.notify();
    }

    pub(crate) fn thread_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let order = newest_first(&self.thread);
        let open = self.selected_message.as_deref();
        let at = order.iter().position(|&i| Some(self.thread[i].id.as_str()) == open);
        let next = row_after(at, delta, order.len());
        if at == Some(next) {
            return;
        }
        let Some(id) = order.get(next).map(|&i| self.thread[i].id.clone()) else {
            return;
        };
        self.open_from_thread(id, cx);
        // now, not when the text is there: without a connection that never comes
        self.show_open_in_thread();
    }

    /// Scroll the conversation to the open mail, else the place of the one before stays.
    pub(crate) fn show_open_in_thread(&self) {
        self.pane_ui.thread_show.set(SHOW_FRAMES);
    }

    /// The scroll itself, from the drawing of the panel. True: one more frame needed.
    pub(super) fn scroll_thread_to_open(&self) -> bool {
        let left = self.pane_ui.thread_show.get();
        if left == 0 {
            return false;
        }
        self.pane_ui.thread_show.set(left - 1);
        let open = self.selected_message.as_deref();
        let order = newest_first(&self.thread);
        let Some(row) = order.iter().position(|&i| Some(self.thread[i].id.as_str()) == open) else {
            return false;
        };
        // the title above the rows is the first child, on the top row show it too
        let child = if row == 0 { 0 } else { row + 1 };
        self.pane_ui.thread_scroll.scroll_to_item(child);
        left > 1
    }

    pub(crate) fn thread_page_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(delta) = key_delta(key, self.thread_page_rows(), self.thread.len() as isize) else {
            return false;
        };
        self.thread_step(delta, cx);
        true
    }

    /// The rows that fit in the panel, one less so the last one stays in sight.
    fn thread_page_rows(&self) -> isize {
        let scroll = &self.pane_ui.thread_scroll;
        let row = scroll.bounds_for_item(1).map_or(0., |b| f32::from(b.size.height));
        if row <= 0. {
            return 1;
        }
        ((f32::from(scroll.bounds().size.height) / row) as isize - 1).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_go_from_new_to_old() {
        let mail = |received| MessageSummary { received, ..Default::default() };
        assert_eq!(newest_first(&[mail(10), mail(30), mail(20)]), [1, 2, 0]);
        assert!(newest_first(&[]).is_empty());
    }

    #[test]
    fn the_keys_stop_at_both_ends() {
        assert_eq!(row_after(Some(2), 1, 8), 3);
        assert_eq!(row_after(Some(0), -1, 8), 0);
        assert_eq!(row_after(Some(7), 1, 8), 7);
        // the open mail is not in it: start on top
        assert_eq!(row_after(None, 1, 8), 0);
        assert_eq!(row_after(Some(0), 1, 0), 0);
    }

    #[test]
    fn a_old_conversation_gets_no_keys() {
        let thread = [MessageSummary { id: "a".into(), ..Default::default() }];
        assert!(has_open(&thread, Some("a")));
        assert!(!has_open(&thread, None));
        assert!(!has_open(&thread, Some("b")));
        assert!(!has_open(&[], Some("a")));
    }

    #[test]
    fn page_keys_and_ends() {
        let go = |key, at| key_delta(key, 3, 8).map(|d| row_after(Some(at), d, 8));
        assert_eq!(go("pagedown", 1), Some(4));
        assert_eq!(go("pagedown", 6), Some(7));
        assert_eq!(go("pageup", 1), Some(0));
        assert_eq!(go("home", 5), Some(0));
        assert_eq!(go("end", 5), Some(7));
        assert_eq!(go("x", 5), None);
    }
}
