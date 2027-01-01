// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tray on linux through the StatusNotifierItem d-bus protocol.

use lang::tr;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use ksni::blocking::{Handle, TrayMethods as _};
use ksni::menu::StandardItem;
use ksni::{Category, Icon, MenuItem, ToolTip};

use super::TrayCommand;

const SIZES: [u32; 3] = [22, 32, 64];

struct Item {
    commands: Sender<TrayCommand>,
    icons: Vec<Icon>,
}

impl Item {
    fn entry(label: &str, command: TrayCommand) -> MenuItem<Self> {
        StandardItem {
            label: label.to_owned(),
            activate: Box::new(move |item: &mut Item| {
                let _ = item.commands.send(command);
            }),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        ::settings::APP_NAME.to_owned()
    }

    fn title(&self) -> String {
        ::settings::DISPLAY_NAME.to_owned()
    }

    fn category(&self) -> Category {
        Category::Communications
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: ::settings::DISPLAY_NAME.to_owned(),
            ..Default::default()
        }
    }

    // a left click opens the window
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.commands.send(TrayCommand::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            Self::entry(tr!("Open"), TrayCommand::Open),
            Self::entry(tr!("New mail"), TrayCommand::NewMail),
            Self::entry(tr!("Sync now"), TrayCommand::Sync),
            MenuItem::Separator,
            Self::entry(tr!("Quit"), TrayCommand::Quit),
        ]
    }
}

pub struct Tray {
    handle: Handle<Item>,
    commands: Mutex<Receiver<TrayCommand>>,
}

impl Tray {
    /// None without a session bus or a tray host.
    pub fn new() -> Option<Self> {
        let icons = icons(super::ICON_PNG)?;
        let (commands, receiver) = channel();
        let handle = match (Item { commands, icons }).spawn() {
            Ok(h) => h,
            Err(e) => {
                tracing::warn!("no tray icon: {e}");
                return None;
            }
        };
        Some(Self {
            handle,
            commands: Mutex::new(receiver),
        })
    }

    /// Blocks until the tray has a command. None when the tray service is gone,
    /// then the waiting thread can stop.
    pub fn next(&self) -> Option<TrayCommand> {
        self.commands.lock().ok()?.recv().ok()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = self.handle.shutdown();
    }
}

/// The icon in the tray sizes, argb32 big endian like the protocol wants.
fn icons(png: &[u8]) -> Option<Vec<Icon>> {
    let img = image::load_from_memory(png).ok()?;
    Some(
        SIZES
            .iter()
            .map(|&s| {
                let rgba = img
                    .resize_exact(s, s, image::imageops::FilterType::Lanczos3)
                    .to_rgba8();
                Icon {
                    width: s as i32,
                    height: s as i32,
                    data: rgba
                        .as_raw()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| [p[3], p[0], p[1], p[2]])
                        .collect(),
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn icons_in_every_size() {
        let list = super::icons(super::super::ICON_PNG).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].data.len(), 22 * 22 * 4);
        assert!(super::icons(b"no png").is_none());
    }
}
