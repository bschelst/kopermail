// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The keys, vim-like: j/k move, enter opens, tab goes to the next pane.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::{App, Focus};

/// lines a page key moves in the reader
const PAGE: u16 = 20;

pub fn on_key(app: &mut App, k: KeyEvent) {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    match k.code {
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('s') => app.sync(),
        KeyCode::Tab => app.focus = next(app.focus),
        KeyCode::BackTab => app.focus = prev(app.focus),
        KeyCode::Esc | KeyCode::Char('h') | KeyCode::Left => app.focus = prev(app.focus),
        KeyCode::Char(c @ '1'..='9') => {
            let i = c as usize - '1' as usize;
            if i < app.accounts.len() && i != app.active {
                app.switch(i);
            }
        }
        _ => match app.focus {
            Focus::Folders => folders(app, k.code),
            Focus::Messages => messages(app, k.code),
            Focus::Reader => reader(app, k.code),
        },
    }
}

fn next(f: Focus) -> Focus {
    match f {
        Focus::Folders => Focus::Messages,
        Focus::Messages => Focus::Reader,
        Focus::Reader => Focus::Folders,
    }
}

fn prev(f: Focus) -> Focus {
    match f {
        Focus::Folders => Focus::Folders,
        Focus::Messages => Focus::Folders,
        Focus::Reader => Focus::Messages,
    }
}

/// New index after a move key, inside 0..len; none for a key that is no move.
fn moved(code: KeyCode, at: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let at = at.unwrap_or(0);
    let last = len - 1;
    let to = match code {
        KeyCode::Char('j') | KeyCode::Down => at.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => at.saturating_sub(1),
        KeyCode::PageDown => at.saturating_add(PAGE as usize),
        KeyCode::PageUp => at.saturating_sub(PAGE as usize),
        KeyCode::Char('g') | KeyCode::Home => 0,
        KeyCode::Char('G') | KeyCode::End => last,
        _ => return None,
    };
    Some(to.min(last))
}

fn folders(app: &mut App, code: KeyCode) {
    if let Some(i) = moved(code, app.folder_state.selected(), app.folders.len()) {
        if Some(i) != app.folder_state.selected() {
            app.folder_state.select(Some(i));
            app.msg_state.select(None);
            app.reload_messages();
        }
        return;
    }
    if matches!(code, KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right) {
        app.focus = Focus::Messages;
    }
}

fn messages(app: &mut App, code: KeyCode) {
    if let Some(i) = moved(code, app.msg_state.selected(), app.messages.len()) {
        app.msg_state.select(Some(i));
        return;
    }
    if matches!(code, KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right) {
        app.open();
    }
}

fn reader(app: &mut App, code: KeyCode) {
    app.scroll = match code {
        KeyCode::Char('j') | KeyCode::Down => app.scroll.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => app.scroll.saturating_sub(1),
        KeyCode::PageDown | KeyCode::Char(' ') => app.scroll.saturating_add(PAGE),
        KeyCode::PageUp => app.scroll.saturating_sub(PAGE),
        KeyCode::Char('g') | KeyCode::Home => 0,
        _ => app.scroll,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_stay_inside_the_list() {
        assert_eq!(moved(KeyCode::Char('j'), Some(2), 3), Some(2));
        assert_eq!(moved(KeyCode::Char('k'), Some(0), 3), Some(0));
        assert_eq!(moved(KeyCode::Char('G'), None, 5), Some(4));
        assert_eq!(moved(KeyCode::PageDown, Some(1), 5), Some(4));
        assert_eq!(moved(KeyCode::Char('j'), None, 0), None);
        assert_eq!(moved(KeyCode::Char('x'), Some(1), 5), None);
    }

    #[test]
    fn tab_goes_round() {
        assert!(next(Focus::Reader) == Focus::Folders);
        assert!(prev(Focus::Folders) == Focus::Folders);
    }
}
