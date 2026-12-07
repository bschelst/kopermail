// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The keys, vim-like: j/k move, enter opens, tab goes to the next pane.

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use crate::actions::Write;
use crate::app::{App, Focus};

/// lines a page key moves in the reader
const PAGE: u16 = 20;
/// lines one turn of the wheel scrolls the reader
const WHEEL: u16 = 3;
/// the longest password typed on the gateway screen
const MAX_TYPED: usize = 256;

pub fn on_key(app: &mut App, k: KeyEvent) {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && k.code == KeyCode::Char('c') {
        app.quit = true;
        return;
    }
    if app.gateways.is_some() {
        return gateway_key(app, k.code);
    }
    if app.confirm.is_some() {
        return confirm_key(app, k.code);
    }
    // a open box or a search being typed takes every key
    if app.overlay_key(k.code) || app.search_key(k.code) {
        return;
    }
    if k.code == KeyCode::Esc && app.end_search() {
        return;
    }
    match k.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('d') | KeyCode::Delete => app.delete(),
        KeyCode::Char('D') => app.delete_forever(),
        KeyCode::Char('a') => app.archive(),
        KeyCode::Char('v') => app.ask_move(),
        KeyCode::Char('u') => app.toggle_read(),
        KeyCode::Char('*') => app.toggle_flag(),
        KeyCode::Char('/') => app.open_search(),
        KeyCode::Char('b') => app.open_book(),
        KeyCode::Char('?') => app.overlay = Some(crate::app::Overlay::Help),
        KeyCode::Char('s') => app.sync(),
        KeyCode::Char('r') => app.write(Write::Reply),
        KeyCode::Char('R') => app.write(Write::ReplyAll),
        KeyCode::Char('f') => app.write(Write::Forward),
        KeyCode::Char('c') => app.write(Write::New),
        KeyCode::Char('w') => app.open_gateways(),
        KeyCode::Char('m') => {
            app.mouse = !app.mouse;
            app.status = if app.mouse {
                "mouse on (m turns it off, to select text again)".into()
            } else {
                "mouse off".into()
            };
        }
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

/// The box of a written mail: y sends, e edits again, d or esc drops it.
fn confirm_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('y') => app.send_confirmed(),
        KeyCode::Char('e') => app.edit_again(),
        KeyCode::Char('d') | KeyCode::Esc => app.drop_mail(),
        _ => {}
    }
}

fn gateway_key(app: &mut App, code: KeyCode) {
    let Some(s) = app.gateways.as_mut() else { return };
    // typing a password: every key is text, enter keeps it, esc throws it away
    if let Some((_, pw)) = s.password.as_mut() {
        match code {
            KeyCode::Enter => app.gateway_password_done(),
            KeyCode::Esc => {
                s.password = None;
                app.status = "password not changed".into();
            }
            KeyCode::Backspace => {
                pw.pop();
            }
            KeyCode::Char(c) if pw.chars().count() < MAX_TYPED => pw.push(c),
            _ => {}
        }
        return;
    }
    if code != KeyCode::Char('d') {
        s.delete_armed = None;
    }
    if let Some(i) = moved(code, s.state.selected(), s.list.len()) {
        s.state.select(Some(i));
        return;
    }
    match code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('w') => app.close_gateways(),
        KeyCode::Char('n') => app.edit_gateway(true),
        KeyCode::Char('e') | KeyCode::Enter => app.edit_gateway(false),
        KeyCode::Char('t') => app.gateway_test(),
        KeyCode::Char('a') => app.gateway_toggle_account(),
        KeyCode::Char('d') => app.gateway_delete(),
        KeyCode::Char('p') => {
            if let Some(id) = s.selected().map(|g| g.id.clone()) {
                s.password = Some((id, String::new()));
                app.status = "type the password, enter keeps it, esc stops".into();
            }
        }
        _ => {}
    }
}

fn inside(r: Rect, col: u16, row: u16) -> bool {
    col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height
}

/// The line of a list under the mouse: the border takes the first row.
fn row_in(r: Rect, row: u16, offset: usize) -> Option<usize> {
    let first = r.y + 1;
    (row >= first && row + 1 < r.y + r.height).then(|| offset + (row - first) as usize)
}

/// Clicks and the wheel, only when the mouse is on (m). A click on the selected mail
/// opens it, like enter.
pub fn on_mouse(app: &mut App, m: MouseEvent) {
    if !app.mouse {
        return;
    }
    let (col, row) = (m.column, m.row);
    let click = m.kind == MouseEventKind::Down(MouseButton::Left);
    // a key at the bottom: the same as pressing it
    if click
        && let Some(code) = app.areas.hints.iter().find(|(r, _)| inside(*r, col, row)).map(|(_, c)| *c)
    {
        on_key(app, KeyEvent::new(code, KeyModifiers::NONE));
        return;
    }
    if app.gateways.is_some() {
        return gateway_mouse(app, m, click);
    }
    if app.confirm.is_some() || app.overlay.is_some() {
        return;
    }
    let a = app.areas.clone();
    let pane = if inside(a.folders, col, row) {
        Focus::Folders
    } else if inside(a.list, col, row) {
        Focus::Messages
    } else if inside(a.reader, col, row) {
        Focus::Reader
    } else {
        return;
    };
    let wheel = match m.kind {
        MouseEventKind::ScrollDown => Some(KeyCode::Down),
        MouseEventKind::ScrollUp => Some(KeyCode::Up),
        _ => None,
    };
    match wheel {
        Some(code) => pane_wheel(app, pane, code),
        None if click => pane_click(app, pane, &a, row),
        None => {}
    }
}

fn pane_wheel(app: &mut App, pane: Focus, code: KeyCode) {
    match pane {
        Focus::Folders => folders(app, code),
        Focus::Messages => messages(app, code),
        Focus::Reader => {
            app.scroll = if code == KeyCode::Down {
                app.scroll.saturating_add(WHEEL)
            } else {
                app.scroll.saturating_sub(WHEEL)
            };
        }
    }
}

fn pane_click(app: &mut App, pane: Focus, a: &crate::app::Areas, row: u16) {
    app.focus = pane;
    match pane {
        Focus::Folders => {
            let Some(i) = row_in(a.folders, row, app.folder_state.offset()) else { return };
            app.pick_folder(i);
        }
        Focus::Messages => {
            let Some(i) = row_in(a.list, row, app.msg_state.offset()) else { return };
            if i >= app.messages.len() {
                return;
            }
            if app.msg_state.selected() == Some(i) {
                app.open();
            } else {
                app.msg_state.select(Some(i));
            }
        }
        Focus::Reader => {}
    }
}

/// On the gateway screen: a click picks a gateway, the wheel moves.
fn gateway_mouse(app: &mut App, m: MouseEvent, click: bool) {
    let area = app.areas.gateways;
    let Some(s) = app.gateways.as_mut() else { return };
    if s.password.is_some() || !inside(area, m.column, m.row) {
        return;
    }
    let code = match m.kind {
        MouseEventKind::ScrollDown => KeyCode::Down,
        MouseEventKind::ScrollUp => KeyCode::Up,
        _ if click => {
            if let Some(i) = row_in(area, m.row, s.state.offset()).filter(|i| *i < s.list.len()) {
                s.state.select(Some(i));
                s.delete_armed = None;
            }
            return;
        }
        _ => return,
    };
    if let Some(i) = moved(code, s.state.selected(), s.list.len()) {
        s.state.select(Some(i));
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
pub(crate) fn moved(code: KeyCode, at: Option<usize>, len: usize) -> Option<usize> {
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
        app.pick_folder(i);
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
    fn a_click_finds_its_line_under_the_border() {
        let r = Rect::new(0, 1, 30, 10);
        assert_eq!(row_in(r, 1, 0), None);
        assert_eq!(row_in(r, 2, 0), Some(0));
        assert_eq!(row_in(r, 4, 5), Some(7));
        assert_eq!(row_in(r, 10, 0), None);
        assert!(inside(r, 29, 10));
        assert!(!inside(r, 30, 10));
    }

    #[test]
    fn tab_goes_round() {
        assert!(next(Focus::Reader) == Focus::Folders);
        assert!(prev(Focus::Folders) == Focus::Folders);
    }
}
