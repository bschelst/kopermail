// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tray on windows and mac with the tray-icon crate. It needs the message loop of the
//! main thread, gpui runs that one.

use lang::tr;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::TrayCommand;

pub struct Tray {
    _icon: TrayIcon,
}

impl Tray {
    pub fn new() -> Option<Self> {
        let img = image::load_from_memory(super::ICON_PNG).ok()?;
        let rgba = img
            .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        let icon = Icon::from_rgba(rgba.into_raw(), 32, 32).ok()?;
        let menu = Menu::new();
        menu.append_items(&[
            &MenuItem::with_id("open", tr!("Open"), true, None),
            &MenuItem::with_id("new", tr!("New mail"), true, None),
            &MenuItem::with_id("sync", tr!("Sync now"), true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("quit", tr!("Quit"), true, None),
        ])
        .ok()?;
        let icon = TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip(::settings::DISPLAY_NAME)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .ok()?;
        Some(Self { _icon: icon })
    }

    pub fn poll(&self) -> Vec<TrayCommand> {
        let mut out = Vec::new();
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            out.push(match ev.id.0.as_str() {
                "open" => TrayCommand::Open,
                "new" => TrayCommand::NewMail,
                "sync" => TrayCommand::Sync,
                "quit" => TrayCommand::Quit,
                _ => continue,
            });
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                out.push(TrayCommand::Open);
            }
        }
        out
    }
}
