// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The two windows of the tray on windows, the statistics and the setup wizard, in
//! plain win32 (windows-sys was there already for the tray). They live on the main
//! thread, the message pump of the tray drives them.

pub mod graph;
pub mod setup;
pub mod stats;

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{GlobalFree, HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateFontW, HFONT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetWindowTextLengthW, GetWindowTextW, IsDialogMessageW, MSG, SendMessageW,
    SetWindowTextW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETFONT,
};

/// "text" as a NUL ended utf-16 string; a lone \n becomes \r\n, the edit control
/// and the static control want that.
pub fn wide(text: &str) -> Vec<u16> {
    text.replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

pub fn instance() -> windows_sys::Win32::Foundation::HINSTANCE {
    // SAFETY: a NULL name gives the handle of this exe, it is never freed.
    unsafe { GetModuleHandleW(std::ptr::null()) }
}

/// A child control or a top window. `id` is the control id (0 for a top window).
pub fn create(
    ex: WINDOW_EX_STYLE,
    class: &[u16],
    text: &str,
    style: WINDOW_STYLE,
    rect: (i32, i32, i32, i32),
    parent: HWND,
    id: usize,
) -> HWND {
    let text = wide(text);
    // SAFETY: class and text are NUL ended and live for the call; for a child the id
    // goes in the menu handle, as win32 wants it.
    let hwnd = unsafe {
        CreateWindowExW(
            ex,
            class.as_ptr(),
            text.as_ptr(),
            style,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            parent,
            id as _,
            instance(),
            std::ptr::null(),
        )
    };
    if !hwnd.is_null() {
        set_font(hwnd, font(false));
    }
    hwnd
}

/// Segoe UI, the font of the system dialogs; one normal and one bold, made once.
pub fn font(bold: bool) -> HFONT {
    thread_local! {
        static FONTS: [HFONT; 2] = [make_font(400), make_font(700)];
    }
    FONTS.with(|f| f[usize::from(bold)])
}

fn make_font(weight: i32) -> HFONT {
    let face = wide("Segoe UI");
    // SAFETY: plain gdi call with a NUL ended name.
    unsafe { CreateFontW(-15, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr()) }
}

pub fn set_font(hwnd: HWND, f: HFONT) {
    // SAFETY: WM_SETFONT takes the font handle in wparam.
    unsafe { SendMessageW(hwnd, WM_SETFONT, f as WPARAM, 1 as LPARAM) };
}

pub fn set_text(hwnd: HWND, text: &str) {
    if get_text(hwnd) == text.replace("\r\n", "\n").replace('\n', "\r\n") {
        return; // no flicker when nothing changed
    }
    let w = wide(text);
    // SAFETY: NUL ended string that lives for the call.
    unsafe { SetWindowTextW(hwnd, w.as_ptr()) };
}

pub fn get_text(hwnd: HWND) -> String {
    // SAFETY: the buffer is one longer than the text, GetWindowTextW writes the NUL.
    unsafe {
        let n = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        String::from_utf16_lossy(&buf[..got.min(n)])
    }
}

/// Put text on the clipboard. False when it did not work (a other app holds it).
pub fn copy_to_clipboard(owner: HWND, text: &str) -> bool {
    let data = wide(text);
    let bytes = data.len() * 2;
    // SAFETY: the global block is filled with exactly `bytes` bytes; after a
    // successful SetClipboardData the system owns it, else it is freed here.
    unsafe {
        if OpenClipboard(owner) == 0 {
            return false;
        }
        EmptyClipboard();
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let mut ok = false;
        if !mem.is_null() {
            let dst = GlobalLock(mem) as *mut u16;
            if !dst.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
                GlobalUnlock(mem);
                ok = !SetClipboardData(u32::from(CF_UNICODETEXT), mem).is_null();
            }
            if !ok {
                GlobalFree(mem);
            }
        }
        CloseClipboard();
        ok
    }
}

/// Tab and Enter in the open windows; true when the message was for one of them.
pub fn dialog_message(msg: &MSG) -> bool {
    for hwnd in [setup::window(), stats::window()] {
        // SAFETY: a window handle of this thread and a message from its queue.
        if !hwnd.is_null() && unsafe { IsDialogMessageW(hwnd, msg) } != 0 {
            return true;
        }
    }
    false
}

/// Window class names, as constants for the calls.
pub fn class_name(name: &str) -> Vec<u16> {
    wide(name)
}

/// null as HWND, for the top windows.
pub fn no_parent() -> HWND {
    null_mut()
}

/// Low and high word of a lparam (sizes, mouse positions).
pub fn loword(l: LPARAM) -> i32 {
    (l as u32 & 0xffff) as i32
}

pub fn hiword(l: LPARAM) -> i32 {
    ((l as u32 >> 16) & 0xffff) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_has_crlf_and_a_nul() {
        assert_eq!(wide("a\nb"), vec![97, 13, 10, 98, 0]);
        assert_eq!(wide("a\r\nb"), vec![97, 13, 10, 98, 0]);
    }
}
