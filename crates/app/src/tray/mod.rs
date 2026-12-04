// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The icon in the system tray: open the window, new mail, sync, quit. Closing the
//! window keeps the app in the tray when that is on. Linux talks StatusNotifierItem
//! over d-bus (kde has it, gnome with the appindicator extension), windows and mac use
//! the tray-icon crate.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, target_os = "macos"))]
mod native;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Open,
    NewMail,
    Sync,
    Quit,
}

/// the png the tray icon is made of
pub const ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/kopermail-64.png");

#[cfg(target_os = "linux")]
pub use linux::Tray;
#[cfg(any(windows, target_os = "macos"))]
pub use native::Tray;

/// No tray on other systems.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub struct Tray;

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
impl Tray {
    pub fn new() -> Option<Self> {
        None
    }
    pub fn poll(&self) -> Vec<TrayCommand> {
        Vec::new()
    }
}
