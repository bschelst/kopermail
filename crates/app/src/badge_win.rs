// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The unread count on the task bar button of windows: a small red overlay icon with
//! the number on it, like outlook does. The pixels are made here, so the tests see
//! them on every os, only the icon and the task bar call are windows.

// outside windows only the tests use the pixel part
#![cfg_attr(not(windows), allow(dead_code))]

/// the overlay icon is 16 x 16, windows scales it with the dpi
const SIZE: usize = 16;
/// 0xAARRGGBB, how a 32 bit bitmap of windows has its bytes (BGRA in memory)
const RED: u32 = 0xFFC4_2B1C;
const WHITE: u32 = 0xFFFF_FFFF;

/// A 3 x 5 pixel font: one row a byte, the 3 low bits from left to right.
fn glyph(c: char) -> Option<[u8; 5]> {
    Some(match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
        _ => return None,
    })
}

/// The 16 x 16 pixels, row by row from the top: a red dot with the text in white.
/// One char is drawn twice as big, more chars at the small size ("99+" fits).
pub(crate) fn overlay_pixels(text: &str) -> Vec<u32> {
    let mut px = vec![0u32; SIZE * SIZE];
    let mid = (SIZE as f32 - 1.0) / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = (x as f32 - mid, y as f32 - mid);
            if dx * dx + dy * dy <= (mid + 0.3) * (mid + 0.3) {
                px[y * SIZE + x] = RED;
            }
        }
    }
    let glyphs: Vec<[u8; 5]> = text.chars().filter_map(glyph).collect();
    if glyphs.is_empty() {
        return px;
    }
    let scale = if glyphs.len() == 1 { 2 } else { 1 };
    let width = glyphs.len() * 3 * scale + (glyphs.len() - 1) * scale;
    let height = 5 * scale;
    let left = SIZE.saturating_sub(width) / 2;
    let top = SIZE.saturating_sub(height) / 2;
    for (i, g) in glyphs.iter().enumerate() {
        let gx = left + i * 4 * scale;
        for (row, bits) in g.iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let (x, y) = (gx + col * scale + sx, top + row * scale + sy);
                        if x < SIZE && y < SIZE {
                            px[y * SIZE + x] = WHITE;
                        }
                    }
                }
            }
        }
    }
    px
}

#[cfg(windows)]
pub(crate) use imp::set_overlay;

#[cfg(windows)]
mod imp {
    use lang::tr;
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, TRUE};
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HICON, ICONINFO, IsWindow,
        IsWindowVisible, WS_EX_TOOLWINDOW,
    };
    use windows::core::PCWSTR;

    use super::SIZE;

    thread_local! {
        // made once on the main thread, com wants it used there
        static BAR: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
        // what went on the button last: count, window, when
        static LAST: Cell<Option<(u32, isize, Instant)>> = const { Cell::new(None) };
    }

    /// The same count is put again after this: a button that was not ready at the start
    /// or a explorer that restarted lost it, the task bar gives no error for that.
    const AGAIN_AFTER: Duration = Duration::from_secs(60);

    /// Put `n` on the task bar button. Called on every change of the shell, so the
    /// same count on a window that is still there returns at once. False when it did
    /// not go (no window yet at the start), the next call tries again.
    pub(crate) fn set_overlay(n: u32) -> bool {
        if let Some((last_n, last_hwnd, at)) = LAST.get() {
            // SAFETY: IsWindow and IsWindowVisible take any value, also a stale one
            let still = unsafe {
                IsWindow(HWND(last_hwnd)).as_bool() && IsWindowVisible(HWND(last_hwnd)).as_bool()
            };
            if last_n == n && still && at.elapsed() < AGAIN_AFTER {
                return true;
            }
        }
        let Some(hwnd) = main_window() else {
            return false;
        };
        let ok = put(hwnd, n);
        LAST.set(ok.then(|| (n, hwnd.0, Instant::now())));
        ok
    }

    fn put(hwnd: HWND, n: u32) -> bool {
        let bar = BAR.with(|b| {
            let mut b = b.borrow_mut();
            if b.is_none() {
                *b = make_bar();
            }
            b.clone()
        });
        let Some(bar) = bar else {
            return false;
        };
        let Some(text) = crate::badge::badge_text(n) else {
            // SAFETY: a null icon takes the overlay away
            return unsafe { bar.SetOverlayIcon(hwnd, HICON(0), PCWSTR::null()) }.is_ok();
        };
        let Some(icon) = make_icon(&text) else {
            return false;
        };
        let desc: Vec<u16> = tr!("{text} unread", text = text)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: icon is ours and valid, desc nul ended and alive during the call; the
        // task bar keeps its own copy of the icon, so it is freed after
        let ok = unsafe { bar.SetOverlayIcon(hwnd, icon, PCWSTR(desc.as_ptr())) }.is_ok();
        // SAFETY: made by CreateIconIndirect above, not used after this
        unsafe {
            let _ = DestroyIcon(icon);
        }
        ok
    }

    fn make_bar() -> Option<ITaskbarList3> {
        // SAFETY: plain com calls on this thread; a com that is there already (gpui
        // starts ole) gives S_FALSE or a other mode, both fine for an in-proc object
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let bar: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| tracing::debug!("task bar list: {e}"))
                .ok()?;
            bar.HrInit().ok()?;
            Some(bar)
        }
    }

    fn make_icon(text: &str) -> Option<HICON> {
        let px = super::overlay_pixels(text);
        // the mask is all 0: the alpha of the colour bitmap says what shows
        let mask_bits = [0u8; SIZE * SIZE / 8];
        // SAFETY: the buffers are SIZE x SIZE of the bit depth asked and live during the
        // calls; the bitmaps are deleted after CreateIconIndirect copied them
        unsafe {
            let color = CreateBitmap(SIZE as i32, SIZE as i32, 1, 32, Some(px.as_ptr().cast()));
            let mask = CreateBitmap(SIZE as i32, SIZE as i32, 1, 1, Some(mask_bits.as_ptr().cast()));
            let info = ICONINFO {
                fIcon: TRUE,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            };
            let icon = CreateIconIndirect(&info);
            let _ = DeleteObject(color);
            let _ = DeleteObject(mask);
            icon.map_err(|e| tracing::debug!("overlay icon: {e}")).ok()
        }
    }

    /// Our pid, the best window so far and its size.
    type Found = (u32, HWND, i64);

    /// The window of ours with a task bar button: visible, no owner, no tool window.
    /// Settings and other windows have a button too, the main window is the biggest.
    fn main_window() -> Option<HWND> {
        let mut found: Found = (std::process::id(), HWND(0), -1);
        // SAFETY: the callback only runs during EnumWindows and gets a pointer to found,
        // which lives on this stack for that whole time
        unsafe {
            let _ = EnumWindows(Some(pick), LPARAM(&mut found as *mut Found as isize));
        }
        (found.1 .0 != 0).then_some(found.1)
    }

    unsafe extern "system" fn pick(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the pointer to found from main_window
        let found = unsafe { &mut *(lp.0 as *mut Found) };
        let mut pid = 0u32;
        // SAFETY: a hwnd EnumWindows gave, plain reads of it
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != found.0 || !IsWindowVisible(hwnd).as_bool() {
                return TRUE;
            }
            if GetWindow(hwnd, GW_OWNER).0 != 0 {
                return TRUE;
            }
            if (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOOLWINDOW.0 != 0 {
                return TRUE;
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() {
                return TRUE;
            }
            let area = i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
            if area > found.2 {
                found.1 = hwnd;
                found.2 = area;
            }
        }
        // go on, a bigger one can come
        TRUE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(px: &[u32], x: usize, y: usize) -> u32 {
        px[y * SIZE + x]
    }

    #[test]
    fn a_red_dot_with_white_text() {
        let px = overlay_pixels("7");
        assert_eq!(px.len(), SIZE * SIZE);
        // the corners stay see-through, the middle of the edge is red
        assert_eq!(at(&px, 0, 0), 0);
        assert_eq!(at(&px, 15, 15), 0);
        assert_eq!(at(&px, 0, 8), RED);
        // one char at double size: the top row of the 7 is white
        assert!(px.iter().filter(|p| **p == WHITE).count() >= 7 * 4);
        let blank = overlay_pixels("");
        assert!(!blank.contains(&WHITE));
    }

    #[test]
    fn ninety_nine_plus_fits() {
        let px = overlay_pixels("99+");
        // every white pixel inside the dot, nothing cut at the edges
        for y in 0..SIZE {
            for x in 0..SIZE {
                if at(&px, x, y) == WHITE {
                    assert!((1..SIZE - 1).contains(&x) && (1..SIZE - 1).contains(&y), "{x},{y}");
                }
            }
        }
        // 3 glyphs: 9 has 12 lit, + has 5
        assert_eq!(px.iter().filter(|p| **p == WHITE).count(), 12 + 12 + 5);
    }
}
