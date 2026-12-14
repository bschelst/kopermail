// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tray > Statistics…: the totals, the throughput graph with a range switch and a
//! table of the open connections. Refreshes once a second while it is open; closed,
//! nothing of it runs.

use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::Arc;

use session::remote::stats::GatewayStats;
use session::remote::stats_view::{COLUMNS, Range, chart, row, totals};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, GetSysColorBrush};
use windows_sys::Win32::UI::Controls::{
    ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, LVCF_FMT, LVCF_TEXT,
    LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_DELETEITEM, LVM_GETITEMCOUNT, LVM_INSERTCOLUMNW,
    LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMTEXTW, LVS_EX_DOUBLEBUFFER,
    LVS_EX_FULLROWSELECT, LVS_NOSORTHEADER, LVS_REPORT, LVS_SINGLESEL, WC_LISTVIEWW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_SETCHECK, BN_CLICKED, BS_AUTORADIOBUTTON, BS_PUSHLIKE, CW_USEDEFAULT, DefWindowProcW,
    DestroyWindow, GetClientRect, IDC_ARROW, KillTimer, LoadCursorW, MINMAXINFO, MoveWindow,
    RegisterClassExW, SW_RESTORE, SW_SHOW, SendMessageW, SetForegroundWindow, SetTimer, ShowWindow,
    WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_GETMINMAXINFO, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_BORDER,
    WS_CHILD, WS_EX_CLIENTEDGE, WS_GROUP, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

use super::{class_name, create, graph, set_text, wide};
use crate::server::Shared;
use crate::traffic::unix_now;

const CLASS: &str = "KopermailGatewayStats";
const TIMER: usize = 1;
const RANGE_ID: usize = 101;
const MARGIN: i32 = 12;
/// column widths; a full IPv6 address fits in the third
const WIDTHS: [i32; 6] = [140, 90, 270, 120, 170, 190];

struct Win {
    hwnd: HWND,
    totals: HWND,
    buttons: [HWND; 3],
    graph: HWND,
    label: HWND,
    list: HWND,
    range: Range,
    shared: Arc<Shared>,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

pub fn window() -> HWND {
    WIN.with(|w| w.try_borrow().ok().and_then(|w| w.as_ref().map(|w| w.hwnd)))
        .unwrap_or(null_mut())
}

/// Open the window, or bring the open one to the front.
pub fn open(shared: Arc<Shared>) {
    let open = window();
    if !open.is_null() {
        // SAFETY: our own top window on this thread
        unsafe {
            ShowWindow(open, SW_RESTORE);
            SetForegroundWindow(open);
        }
        return;
    }
    register();
    let top = create(
        0,
        &class_name(CLASS),
        "kopermail-gateway statistics",
        WS_OVERLAPPEDWINDOW,
        (CW_USEDEFAULT, CW_USEDEFAULT, 1060, 720),
        null_mut(),
        0,
    );
    if top.is_null() {
        tracing::warn!("the statistics window did not open");
        return;
    }
    let child = |class: &[u16], text: &str, style, id| {
        create(
            0,
            class,
            text,
            WS_CHILD | WS_VISIBLE | style,
            (0, 0, 10, 10),
            top,
            id,
        )
    };
    let static_class = class_name("STATIC");
    let button = class_name("BUTTON");
    let totals = child(&static_class, "", 0, 0);
    let buttons = [0, 1, 2].map(|i| {
        let group = if i == 0 { WS_GROUP | WS_TABSTOP } else { 0 };
        let style = (BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32 | group;
        child(&button, Range::ALL[i].label(), style, RANGE_ID + i)
    });
    let graph = child(&class_name(graph::CLASS), "", 0, 0);
    let label = child(&static_class, "", 0, 0);
    let list = make_list(top);
    WIN.with(|w| {
        *w.borrow_mut() = Some(Win {
            hwnd: top,
            totals,
            buttons,
            graph,
            label,
            list,
            range: Range::TenMinutes,
            shared,
        });
    });
    layout(top);
    refresh();
    // SAFETY: our window; the timer dies with it (WM_DESTROY kills it too)
    unsafe {
        SetTimer(top, TIMER, 1000, None);
        ShowWindow(top, SW_SHOW);
        SetForegroundWindow(top);
    }
}

fn register() {
    // SAFETY: plain struct setup, comctl32 for the list view
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        };
        InitCommonControlsEx(&icc);
        let class = class_name(CLASS);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: super::instance(),
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
    }
    graph::register();
}

fn make_list(parent: HWND) -> HWND {
    let style = WS_CHILD
        | WS_VISIBLE
        | WS_BORDER
        | WS_TABSTOP
        | LVS_REPORT
        | LVS_SINGLESEL
        | LVS_NOSORTHEADER;
    let list = create(
        WS_EX_CLIENTEDGE,
        WC_LISTVIEW_NAME.with(|c| c.clone()).as_slice(),
        "",
        style,
        (0, 0, 10, 10),
        parent,
        0,
    );
    // SAFETY: list view messages with structs that live for the call
    unsafe {
        let ex = (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize;
        SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, ex);
        for (i, (name, width)) in COLUMNS.iter().zip(WIDTHS).enumerate() {
            let mut text = wide(name);
            let col = LVCOLUMNW {
                mask: LVCF_TEXT | LVCF_WIDTH | LVCF_FMT,
                fmt: 0,
                cx: width,
                pszText: text.as_mut_ptr(),
                cchTextMax: 0,
                iSubItem: i as i32,
                iImage: 0,
                iOrder: 0,
                cxMin: 0,
                cxDefault: 0,
                cxIdeal: 0,
            };
            SendMessageW(list, LVM_INSERTCOLUMNW, i, &col as *const _ as LPARAM);
        }
    }
    list
}

thread_local! {
    // WC_LISTVIEWW is a pointer constant, a owned copy of the name is simpler here
    static WC_LISTVIEW_NAME: Vec<u16> = {
        let mut v = Vec::new();
        // SAFETY: WC_LISTVIEWW is a static NUL ended utf-16 string
        unsafe {
            let mut p = WC_LISTVIEWW;
            while *p != 0 {
                v.push(*p);
                p = p.add(1);
            }
        }
        v.push(0);
        v
    };
}

fn layout(hwnd: HWND) {
    let Some((totals, buttons, graph, label, list)) = WIN.with(|w| {
        w.borrow()
            .as_ref()
            .map(|w| (w.totals, w.buttons, w.graph, w.label, w.list))
    }) else {
        return;
    };
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: plain size query and moves of our own children
    unsafe {
        GetClientRect(hwnd, &mut rc);
        let w = rc.right - 2 * MARGIN;
        let h = rc.bottom;
        MoveWindow(totals, MARGIN, MARGIN, w, 66, 1);
        for (i, b) in buttons.iter().enumerate() {
            MoveWindow(*b, MARGIN + i as i32 * 96, 86, 90, 28, 1);
        }
        let gy = 122;
        let gh = ((h - gy) * 45 / 100).max(160);
        MoveWindow(graph, MARGIN, gy, w, gh, 1);
        let ly = gy + gh + 10;
        MoveWindow(label, MARGIN, ly, w, 22, 1);
        MoveWindow(list, MARGIN, ly + 24, w, (h - ly - 24 - MARGIN).max(60), 1);
    }
}

/// Fresh numbers into the window.
fn refresh() {
    let Some((range, shared, ctl)) = WIN.with(|w| {
        w.borrow().as_ref().map(|w| {
            (
                w.range,
                w.shared.clone(),
                (w.totals, w.buttons, w.graph, w.label, w.list),
            )
        })
    }) else {
        return;
    };
    let (totals_h, buttons, graph_h, label_h, list) = ctl;
    let s = shared.traffic.snapshot(unix_now());
    set_text(totals_h, &totals_text(&s));
    for (i, b) in buttons.iter().enumerate() {
        let on = usize::from(Range::ALL[i] == range);
        // SAFETY: a button message to our own child
        unsafe { SendMessageW(*b, BM_SETCHECK, on, 0) };
    }
    graph::show(graph_h, chart(&s, range));
    set_text(label_h, &list_label(s.conns.len()));
    let rows: Vec<[String; 6]> = s.conns.iter().map(|c| row(c, s.now)).collect();
    fill_list(list, &rows);
}

fn totals_text(s: &GatewayStats) -> String {
    let t = totals(s);
    t.chunks(2)
        .map(|pair| {
            pair.iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join("        ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn list_label(n: usize) -> String {
    match n {
        0 => {
            "Open connections: none right now. They show here while Kopermail is connected.".into()
        }
        1 => "Open connections (1)".into(),
        n => format!("Open connections ({n})"),
    }
}

fn fill_list(list: HWND, rows: &[[String; 6]]) {
    // SAFETY: list view messages with item structs and strings that live per call
    unsafe {
        let mut count = SendMessageW(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
        while count > rows.len() {
            count -= 1;
            SendMessageW(list, LVM_DELETEITEM, count, 0);
        }
        for (i, cells) in rows.iter().enumerate() {
            for (sub, cell) in cells.iter().enumerate() {
                let mut text = wide(cell);
                let mut item: LVITEMW = std::mem::zeroed();
                item.mask = LVIF_TEXT;
                item.iItem = i as i32;
                item.iSubItem = sub as i32;
                item.pszText = text.as_mut_ptr();
                if sub == 0 && i >= count {
                    SendMessageW(list, LVM_INSERTITEMW, 0, &item as *const _ as LPARAM);
                } else {
                    SendMessageW(list, LVM_SETITEMTEXTW, i, &item as *const _ as LPARAM);
                }
            }
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => layout(hwnd),
        WM_TIMER if w == TIMER => refresh(),
        WM_COMMAND => {
            let id = w & 0xffff;
            let code = (w >> 16) as u32;
            if code == BN_CLICKED && (RANGE_ID..RANGE_ID + 3).contains(&id) {
                WIN.with(|st| {
                    if let Some(st) = st.borrow_mut().as_mut() {
                        st.range = Range::ALL[id - RANGE_ID];
                    }
                });
                refresh();
            }
        }
        WM_GETMINMAXINFO => {
            // SAFETY: lparam is a MINMAXINFO for this message
            if let Some(mm) = unsafe { (l as *mut MINMAXINFO).as_mut() } {
                mm.ptMinTrackSize.x = 640;
                mm.ptMinTrackSize.y = 480;
            }
        }
        WM_CLOSE => {
            // SAFETY: our own window
            unsafe { DestroyWindow(hwnd) };
        }
        WM_DESTROY => {
            // SAFETY: the timer of this window
            unsafe { KillTimer(hwnd, TIMER) };
            WIN.with(|st| st.borrow_mut().take());
        }
        // SAFETY: default handling of everything else
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    0
}
