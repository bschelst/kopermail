// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Kopermail as the program for .eml files (and mail links), per system:
//! Linux sets it with xdg-mime, macOS with Launch Services, Windows lets the user pick
//! it in Default apps after we registered (a program may not set it there itself).
//! All calls block (a process or the registry), so from a background thread.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
use macos as os;
#[cfg(windows)]
use windows as os;

/// how it went
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Made {
    /// Kopermail opens them now
    Done,
    /// the system shows its own page, the user picks Kopermail there (Windows)
    #[cfg_attr(not(windows), allow(dead_code))]
    UserPicks,
}

/// is Kopermail now the program for .eml files
pub(crate) fn is_default() -> bool {
    os::is_default()
}

pub(crate) fn make_default() -> Result<Made, String> {
    os::make_default()
}

/// At the start: a registration made before points to this program again (a moved
/// or updated exe on Windows). Nothing when it was never made.
pub(crate) fn refresh() {
    #[cfg(windows)]
    os::refresh();
}

/// the app id of our notifications on windows
#[cfg(windows)]
pub(crate) const NOTE_APP_ID: &str = "io.github.bschelst.Kopermail";

/// Windows: the app id of the notifications with our name and logo. False: not made,
/// the notification goes without (then windows names it after the shell).
#[cfg(windows)]
pub(crate) fn register_note_app(icon_png: &str) -> bool {
    match windows::register_note_app(NOTE_APP_ID, icon_png) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("no app id for notifications: {e}");
            false
        }
    }
}
