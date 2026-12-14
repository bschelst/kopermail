// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The throughput graph of the statistics window: a child window that paints the
//! bars with gdi, in (blue) and out (orange) stacked, a axis top and three labels.
//! Painted in a memory bitmap first, a refresh every second does not flicker.

use std::cell::RefCell;

use session::remote::stats_view::{Chart, bar_px, bar_span, nice_top, rate_text, size_text};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateSolidBrush, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetSysColor, HDC, InvalidateRect,
    PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, IDC_ARROW, LoadCursorW, RegisterClassExW, WM_ERASEBKGND,
    WM_PAINT, WNDCLASSEXW,
};

use super::{class_name, wide};

thread_local! {
    static CHART: RefCell<Option<Chart>> = const { RefCell::new(None) };
}

const IN: COLORREF = rgb(0, 95, 184);
const OUT: COLORREF = rgb(202, 80, 16);
const GRID: COLORREF = rgb(200, 200, 200);
const MUTED: COLORREF = rgb(110, 110, 110);
/// room for the axis text left, the legend on top and the labels below
const AXIS_W: i32 = 80;
const TOP: i32 = 24;
const BOTTOM: i32 = 22;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

pub const CLASS: &str = "KopermailGatewayGraph";

pub fn register() {
    let class = class_name(CLASS);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: super::instance(),
        hIcon: std::ptr::null_mut(),
        // SAFETY: a system cursor, no module handle needed
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    // SAFETY: the struct is complete; a second register just fails, that is fine.
    unsafe { RegisterClassExW(&wc) };
}

/// New numbers: kept for the next paint.
pub fn show(hwnd: HWND, chart: Chart) {
    let changed = CHART.with(|c| {
        let mut c = c.borrow_mut();
        let changed = c.as_ref() != Some(&chart);
        *c = Some(chart);
        changed
    });
    if changed {
        // SAFETY: our own child window; no erase, the paint covers it all.
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            // SAFETY: the usual BeginPaint/EndPaint pair on this window.
            unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                paint(hwnd, hdc);
                EndPaint(hwnd, &ps);
            }
            0
        }
        // SAFETY: default handling of everything else
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn text(hdc: HDC, s: &str, mut r: RECT, flags: u32, color: COLORREF) {
    let w = wide(s);
    // SAFETY: the string is NUL ended (-1 length), the rect lives for the call.
    unsafe {
        SetTextColor(hdc, color);
        DrawTextW(
            hdc,
            w.as_ptr(),
            -1,
            &mut r,
            flags | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

fn fill(hdc: HDC, r: RECT, color: COLORREF) {
    // SAFETY: a brush made and deleted here.
    unsafe {
        let b = CreateSolidBrush(color);
        FillRect(hdc, &r, b);
        DeleteObject(b);
    }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn paint(hwnd: HWND, target: HDC) {
    let mut rc = rect(0, 0, 0, 0);
    // SAFETY: memory dc and bitmap of the client size, selected, copied and freed.
    unsafe {
        GetClientRect(hwnd, &mut rc);
        let (w, h) = (rc.right.max(1), rc.bottom.max(1));
        let hdc = CreateCompatibleDC(target);
        let bmp = CreateCompatibleBitmap(target, w, h);
        let old_bmp = SelectObject(hdc, bmp);
        let old_font = SelectObject(hdc, super::font(false));
        SetBkMode(hdc, TRANSPARENT as i32);
        fill(hdc, rc, GetSysColor(COLOR_WINDOW));
        CHART.with(|c| draw(hdc, w, h, c.borrow().as_ref()));
        BitBlt(target, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
        SelectObject(hdc, old_font);
        SelectObject(hdc, old_bmp);
        DeleteObject(bmp);
        DeleteDC(hdc);
    }
}

fn draw(hdc: HDC, w: i32, h: i32, chart: Option<&Chart>) {
    // SAFETY: plain color query
    let ink = unsafe { GetSysColor(COLOR_WINDOWTEXT) };
    let Some(chart) = chart else {
        text(
            hdc,
            "Loading…",
            rect(0, 0, w, h),
            DT_CENTER | DT_VCENTER,
            MUTED,
        );
        return;
    };
    let plot = rect(
        AXIS_W,
        TOP,
        (w - 8).max(AXIS_W + 1),
        (h - BOTTOM).max(TOP + 1),
    );
    let (pw, ph) = (
        (plot.right - plot.left) as u32,
        (plot.bottom - plot.top) as u32,
    );
    let peak = chart.peak();
    let top = nice_top(peak);
    let fmt = |v: u64| {
        if chart.is_rate {
            rate_text(v)
        } else {
            size_text(v)
        }
    };
    // grid lines at the top, the middle and the bottom with their value left of them
    for (frac, value) in [(0, top), (1, top / 2), (2, 0)] {
        // a empty graph has no scale, only its zero line
        if peak == 0 && frac < 2 {
            continue;
        }
        let y = plot.top + (ph as i32 - 1) * frac / 2;
        fill(hdc, rect(plot.left, y, plot.right, y + 1), GRID);
        text(
            hdc,
            &fmt(value),
            rect(0, y - 9, AXIS_W - 6, y + 9),
            DT_RIGHT | DT_VCENTER,
            MUTED,
        );
    }
    for (i, b) in chart.points.iter().enumerate() {
        let (x0, x1) = bar_span(i, chart.points.len(), pw);
        let total = bar_px(b.total(), top, ph);
        // the split by share, so in + out is exactly the bar of the total
        let hin = if b.total() == 0 {
            0
        } else {
            (u128::from(total) * u128::from(b.inn) / u128::from(b.total())) as u32
        };
        let (left, right) = (plot.left + x0 as i32, plot.left + x1 as i32);
        let base = plot.bottom;
        fill(hdc, rect(left, base - hin as i32, right, base), IN);
        fill(
            hdc,
            rect(left, base - total as i32, right, base - hin as i32),
            OUT,
        );
    }
    if peak == 0 {
        let msg = "No traffic in this time";
        text(hdc, msg, plot, DT_CENTER | DT_VCENTER, MUTED);
    }
    // legend top right, the peak top left
    fill(hdc, rect(w - 150, 7, w - 140, 17), IN);
    text(
        hdc,
        "in",
        rect(w - 136, 0, w - 90, TOP),
        DT_LEFT | DT_VCENTER,
        ink,
    );
    fill(hdc, rect(w - 90, 7, w - 80, 17), OUT);
    text(
        hdc,
        "out",
        rect(w - 76, 0, w - 8, TOP),
        DT_LEFT | DT_VCENTER,
        ink,
    );
    let what = if chart.is_rate {
        "Throughput"
    } else {
        "Per day"
    };
    text(
        hdc,
        &format!("{what}, peak {}", fmt(peak)),
        rect(8, 0, w - 160, TOP),
        DT_LEFT | DT_VCENTER,
        ink,
    );
    let y = plot.bottom + 2;
    let band = rect(plot.left, y, plot.right, y + BOTTOM - 2);
    text(hdc, &chart.labels[0], band, DT_LEFT, MUTED);
    text(hdc, &chart.labels[1], band, DT_CENTER, MUTED);
    text(hdc, &chart.labels[2], band, DT_RIGHT, MUTED);
}
