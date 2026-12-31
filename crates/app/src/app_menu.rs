// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! macOS: the menu bar of the app (About, Settings, Quit with Cmd-Q) and a click on
//! the Dock icon brings the window back. The window closes to the tray, without this
//! a mac user had no Cmd-Q and no way back but the menu bar icon.
//! The actions work on every system, only the mac gets the menu and its keys.

use lang::tr;
use gpui::{App, Entity, Global, KeyBinding, Menu, MenuItem, SystemMenuType, actions};

use crate::settings::Section;
use crate::state::Shell;

actions!(app_menu, [AboutKopermail, OpenSettings, QuitKopermail]);

/// the shell for handlers that get only the app (the Dock, the menu)
struct MainShell(Entity<Shell>);

impl Global for MainShell {}

pub(crate) fn install(shell: &Entity<Shell>, cx: &mut App) {
    cx.set_global(MainShell(shell.clone()));
    cx.on_action(|_: &QuitKopermail, cx| cx.quit());
    cx.on_action(|_: &OpenSettings, cx| open_page(Section::General, cx));
    cx.on_action(|_: &AboutKopermail, cx| open_page(Section::About, cx));
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.bind_keys(menu_keys());
    set_menus(cx);
}

/// The menu of the mac, again after the language changed.
pub(crate) fn set_menus(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.set_menus([Menu::new("Kopermail").items([
        MenuItem::action(tr!("About Kopermail"), AboutKopermail),
        MenuItem::separator(),
        MenuItem::action(tr!("Settings…"), OpenSettings),
        MenuItem::separator(),
        MenuItem::os_submenu(tr!("Services"), SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action(tr!("Quit Kopermail"), QuitKopermail),
    ])]);
}

/// Cmd-Q and Cmd-, on the mac, none elsewhere. keymap::apply binds them again after
/// it cleared all keys.
pub(crate) fn menu_keys() -> Vec<KeyBinding> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    vec![
        KeyBinding::new("cmd-q", QuitKopermail, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
    ]
}

/// The Dock icon clicked (or the app started again from Finder): the window comes
/// back from the tray.
pub(crate) fn reopen(cx: &mut App) {
    if let Some(shell) = cx.try_global::<MainShell>().map(|m| m.0.clone()) {
        crate::show_main_window(&shell, cx);
    }
}

pub(crate) fn open_page(section: Section, cx: &mut App) {
    let Some(shell) = cx.try_global::<MainShell>().map(|m| m.0.clone()) else {
        return;
    };
    crate::show_main_window(&shell, cx);
    let handle = shell.read(cx).main_window;
    let _ = handle.update(cx, |_, window, cx| {
        shell.update(cx, |s, cx| {
            s.open_section(section, window, cx);
            cx.notify();
        });
    });
}
