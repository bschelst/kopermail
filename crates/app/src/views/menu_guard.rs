// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A hover card and a right click menu on the same spot: the card stays away while
//! the menu is open, else it was drawn over the menu.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, DismissEvent, Window};
use gpui_kit::component::menu::PopupMenu;

static OPEN: AtomicBool = AtomicBool::new(false);

/// a menu with a hover card under it is open now
pub(crate) fn menu_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// Call from the menu builder: marks it open until it is dismissed.
pub(crate) fn opened(window: &mut Window, cx: &mut gpui::Context<PopupMenu>) {
    OPEN.store(true, Ordering::Relaxed);
    let me = cx.entity();
    window
        .subscribe(&me, cx, |_, _: &DismissEvent, window: &mut Window, _: &mut App| {
            OPEN.store(false, Ordering::Relaxed);
            window.refresh();
        })
        .detach();
    window.refresh();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_at_start() {
        assert!(!menu_open());
    }
}
