// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The setup wizard as a window: on the first start, and from Tray > Set up…. All
//! checks and the saving are in crate::setup, this only shows the steps.

use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::Arc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, GetSysColorBrush, HDC, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_DEFPUSHBUTTON,
    BS_PUSHBUTTON, CW_USEDEFAULT, DefWindowProcW, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL,
    ES_MULTILINE, ES_NUMBER, ES_PASSWORD, ES_READONLY, GetMessageW, IDC_ARROW, LoadCursorW, MSG,
    PostQuitMessage, RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOW, SendMessageW,
    SetForegroundWindow, ShowWindow, TranslateMessage, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC,
    WM_DESTROY, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_GROUP, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VSCROLL,
};

use super::{class_name, create, font, get_text, set_font, set_text};
use crate::config::{Config, Paths};
use crate::server::Shared;
use crate::setup::{REMOTE_WARNING, Step, WELCOME, Wizard, browser_lines, copy_text, summary};

const CLASS: &str = "KopermailGatewaySetup";
const W: i32 = 660;
const H: i32 = 560;
const IDOK: usize = 1;
const IDCANCEL: usize = 2;

/// The controls, by index.
#[derive(Clone, Copy)]
enum C {
    Title,
    Body,
    Local,
    Network,
    IpLabel,
    Ip,
    Remote,
    Warning,
    PortLabel,
    Port,
    UserLabel,
    User,
    PwLabel,
    Pw,
    AgainLabel,
    Again,
    Note,
    Summary,
    Copy,
    Copied,
    Error,
    Back,
    Next,
    Cancel,
}
const COUNT: usize = C::Cancel as usize + 1;
/// control ids are the index plus this
const ID_BASE: usize = 200;

struct Setup {
    hwnd: HWND,
    c: [HWND; COUNT],
    wiz: Wizard,
    paths: Paths,
    shared: Option<Arc<Shared>>,
    blocking: bool,
}

thread_local! {
    static SETUP: RefCell<Option<Setup>> = const { RefCell::new(None) };
}

pub fn window() -> HWND {
    SETUP
        .with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|s| s.hwnd)))
        .unwrap_or(null_mut())
}

fn controls() -> Option<[HWND; COUNT]> {
    SETUP.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|s| s.c)))
}

/// From the tray of the running gateway.
pub fn open(shared: Arc<Shared>) {
    let running = shared.config().listen;
    let paths = crate::config::Paths {
        root: shared.paths.root.clone(),
    };
    open_with(paths, Some(shared), Some(running), false);
}

/// The first start: the window, and wait here until it is closed.
pub fn run_blocking(paths: &Paths) {
    let paths = Paths {
        root: paths.root.clone(),
    };
    open_with(paths, None, None, true);
    if window().is_null() {
        return;
    }
    // SAFETY: the usual message loop of this thread; WM_QUIT ends it
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if super::dialog_message(&msg) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn open_with(paths: Paths, shared: Option<Arc<Shared>>, running: Option<String>, blocking: bool) {
    let open = window();
    if !open.is_null() {
        // SAFETY: our own top window
        unsafe {
            ShowWindow(open, SW_RESTORE);
            SetForegroundWindow(open);
        }
        return;
    }
    register();
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let top = create(
        0,
        &class_name(CLASS),
        "Set up kopermail-gateway",
        style,
        (CW_USEDEFAULT, CW_USEDEFAULT, W, H),
        null_mut(),
        0,
    );
    if top.is_null() {
        tracing::warn!("the setup window did not open");
        return;
    }
    let c = make_controls(top);
    let wiz = Wizard::new(&paths, running);
    SETUP.with(|s| {
        *s.borrow_mut() = Some(Setup {
            hwnd: top,
            c,
            wiz,
            paths,
            shared,
            blocking,
        });
    });
    show_step(None);
    // SAFETY: our own window
    unsafe {
        ShowWindow(top, SW_SHOW);
        SetForegroundWindow(top);
    }
}

fn register() {
    let class = class_name(CLASS);
    // SAFETY: a complete class struct; a second register just fails
    unsafe {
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
}

/// Every control once, at its place; show_step hides what a step does not use.
fn make_controls(top: HWND) -> [HWND; COUNT] {
    let (st, bt, ed) = (
        class_name("STATIC"),
        class_name("BUTTON"),
        class_name("EDIT"),
    );
    let x = 24;
    let full = W - 2 * x - 16;
    let tab = WS_TABSTOP;
    let edit = |c: C, style: u32, r: (i32, i32, i32, i32)| {
        create(
            WS_EX_CLIENTEDGE,
            &ed,
            "",
            WS_CHILD | tab | ES_AUTOHSCROLL as u32 | style,
            r,
            top,
            ID_BASE + c as usize,
        )
    };
    let mk = |c: C, class: &[u16], text: &str, style: u32, r| {
        create(
            0,
            class,
            text,
            WS_CHILD | style,
            r,
            top,
            ID_BASE + c as usize,
        )
    };
    let mut h = [null_mut(); COUNT];
    h[C::Title as usize] = mk(C::Title, &st, "", 0, (x, 16, full, 28));
    h[C::Body as usize] = mk(C::Body, &st, "", 0, (x, 52, full, 120));
    let radio = (BS_AUTORADIOBUTTON as u32) | tab;
    h[C::Local as usize] = mk(
        C::Local,
        &bt,
        "Only this machine (127.0.0.1)",
        radio | WS_GROUP,
        (x, 150, full, 24),
    );
    h[C::Network as usize] = mk(
        C::Network,
        &bt,
        "The network: Kopermail runs on another computer",
        radio,
        (x, 178, full, 24),
    );
    h[C::IpLabel as usize] = mk(
        C::IpLabel,
        &st,
        "IP address of this machine to listen on:",
        0,
        (x + 24, 212, 300, 20),
    );
    h[C::Ip as usize] = edit(C::Ip, 0, (x + 24, 234, 300, 26));
    h[C::Remote as usize] = mk(
        C::Remote,
        &bt,
        "Allow connections from the network (allow_remote)",
        (BS_AUTOCHECKBOX as u32) | tab | WS_GROUP,
        (x + 24, 270, full - 24, 24),
    );
    h[C::Warning as usize] = mk(
        C::Warning,
        &st,
        REMOTE_WARNING,
        0,
        (x + 24, 298, full - 24, 60),
    );
    h[C::PortLabel as usize] = mk(C::PortLabel, &st, "Port:", 0, (x, 150, 200, 20));
    h[C::Port as usize] = edit(C::Port, ES_NUMBER as u32, (x, 172, 120, 26));
    h[C::UserLabel as usize] = mk(C::UserLabel, &st, "User name:", 0, (x, 150, 300, 20));
    h[C::User as usize] = edit(C::User, 0, (x, 172, 300, 26));
    h[C::PwLabel as usize] = mk(
        C::PwLabel,
        &st,
        "Password (12 characters or more):",
        0,
        (x, 208, 300, 20),
    );
    h[C::Pw as usize] = edit(C::Pw, ES_PASSWORD as u32, (x, 230, 300, 26));
    h[C::AgainLabel as usize] = mk(C::AgainLabel, &st, "Password again:", 0, (x, 266, 300, 20));
    h[C::Again as usize] = edit(C::Again, ES_PASSWORD as u32, (x, 288, 300, 26));
    h[C::Note as usize] = mk(C::Note, &st, "", 0, (x, 324, full, 40));
    let ro = (ES_MULTILINE | ES_READONLY) as u32 | WS_VSCROLL;
    h[C::Summary as usize] = create(
        WS_EX_CLIENTEDGE,
        &ed,
        "",
        WS_CHILD | tab | ro,
        (x, 52, full, 330),
        top,
        ID_BASE + C::Summary as usize,
    );
    h[C::Copy as usize] = mk(
        C::Copy,
        &bt,
        "Copy address, fingerprint and user",
        (BS_PUSHBUTTON as u32) | tab,
        (x, 392, 260, 30),
    );
    h[C::Copied as usize] = mk(C::Copied, &st, "", 0, (x + 272, 398, 200, 22));
    h[C::Error as usize] = mk(C::Error, &st, "", 0, (x, 430, full, 40));
    let by = H - 90;
    h[C::Back as usize] = mk(
        C::Back,
        &bt,
        "< Back",
        (BS_PUSHBUTTON as u32) | tab,
        (W - 16 - 3 * 108 - 24, by, 100, 30),
    );
    h[C::Next as usize] = mk(
        C::Next,
        &bt,
        "Next >",
        (BS_DEFPUSHBUTTON as u32) | tab,
        (W - 16 - 2 * 108 - 24, by, 100, 30),
    );
    h[C::Cancel as usize] = mk(
        C::Cancel,
        &bt,
        "Cancel",
        (BS_PUSHBUTTON as u32) | tab,
        (W - 16 - 108 - 24, by, 100, 30),
    );
    set_font(h[C::Title as usize], font(true));
    h
}

/// Which controls a step shows.
fn visible(step: Step) -> &'static [C] {
    match step {
        Step::Welcome | Step::Browser => &[C::Body],
        Step::Address => &[
            C::Body,
            C::Local,
            C::Network,
            C::IpLabel,
            C::Ip,
            C::Remote,
            C::Warning,
        ],
        Step::Port => &[C::Body, C::PortLabel, C::Port],
        Step::User => &[
            C::Body,
            C::UserLabel,
            C::User,
            C::PwLabel,
            C::Pw,
            C::AgainLabel,
            C::Again,
            C::Note,
        ],
        Step::Summary => &[C::Summary, C::Copy, C::Copied],
    }
}

fn body(wiz: &Wizard, paths: &Paths) -> String {
    match wiz.step {
        Step::Welcome => WELCOME.into(),
        Step::Address => {
            "Where does Kopermail run? Only this machine is the safe default. Pick the \
            network when Kopermail runs on another computer, such as the host of this VM."
                .into()
        }
        Step::Port => "The TCP port the gateway listens on. 9443 is the default, pick another \
            one when something else uses it."
            .into(),
        Step::User => "Kopermail signs in to the gateway with this user and password. Only a \
            hash of the password is saved on this machine."
            .into(),
        Step::Browser => {
            browser_lines(&Config::load(&paths.config()).unwrap_or_default()).join("\n")
        }
        Step::Summary => String::new(),
    }
}

/// Put the step on screen; `error` under it when Next was refused.
fn show_step(error: Option<String>) {
    let Some(view) = SETUP.with(|s| {
        s.try_borrow().ok().and_then(|s| {
            s.as_ref().map(|s| {
                let w = &s.wiz;
                let exists = crate::setup::apply::user_exists(&s.paths, &w.user).unwrap_or(false);
                (
                    s.c,
                    w.clone(),
                    body(w, &s.paths),
                    exists,
                    w.done.as_ref().map(summary),
                )
            })
        })
    }) else {
        return;
    };
    let (c, wiz, body_text, exists, summary_text) = view;
    let ctl = |x: C| c[x as usize];
    let title = format!(
        "Step {} of {}: {}",
        wiz.step.index() + 1,
        Step::ALL.len(),
        wiz.step.title()
    );
    set_text(ctl(C::Title), &title);
    set_text(ctl(C::Body), &body_text);
    let shown = visible(wiz.step);
    // SAFETY: show, enable and check messages to our own children
    unsafe {
        for (i, h) in c.iter().enumerate() {
            let always = i >= C::Error as usize || i == C::Title as usize;
            let on = always || shown.iter().any(|x| *x as usize == i);
            ShowWindow(*h, if on { SW_SHOW } else { SW_HIDE });
        }
        SendMessageW(ctl(C::Local), BM_SETCHECK, usize::from(!wiz.network), 0);
        SendMessageW(ctl(C::Network), BM_SETCHECK, usize::from(wiz.network), 0);
        SendMessageW(
            ctl(C::Remote),
            BM_SETCHECK,
            usize::from(wiz.allow_remote),
            0,
        );
        for x in [C::IpLabel, C::Ip, C::Remote, C::Warning] {
            EnableWindow(ctl(x), i32::from(wiz.network));
        }
        EnableWindow(
            ctl(C::Back),
            i32::from(!matches!(wiz.step, Step::Welcome | Step::Summary)),
        );
        ShowWindow(
            ctl(C::Cancel),
            if wiz.step == Step::Summary {
                SW_HIDE
            } else {
                SW_SHOW
            },
        );
    }
    set_text(ctl(C::Ip), &wiz.ip);
    set_text(ctl(C::Port), &wiz.port);
    set_text(ctl(C::User), &wiz.user);
    if wiz.step != Step::User {
        set_text(ctl(C::Pw), "");
        set_text(ctl(C::Again), "");
    }
    let note = if exists && !wiz.user.is_empty() {
        "This user exists. Leave both password fields empty to keep its password."
    } else {
        ""
    };
    set_text(ctl(C::Note), note);
    set_text(ctl(C::Summary), summary_text.as_deref().unwrap_or(""));
    let next = match wiz.step {
        Step::Browser => "Save setup",
        Step::Summary => "Close",
        _ => "Next >",
    };
    set_text(ctl(C::Next), next);
    set_text(ctl(C::Error), error.as_deref().unwrap_or(""));
}

/// The typed values into the wizard.
fn read_fields(c: &[HWND; COUNT]) -> impl FnOnce(&mut Wizard) {
    let ctl = |x: C| c[x as usize];
    // SAFETY: check state of our own buttons
    let checked = |x: C| unsafe { SendMessageW(ctl(x), BM_GETCHECK, 0, 0) } == 1;
    let (network, allow) = (checked(C::Network), checked(C::Remote));
    let (ip, port, user) = (
        get_text(ctl(C::Ip)),
        get_text(ctl(C::Port)),
        get_text(ctl(C::User)),
    );
    let (pw, again) = (get_text(ctl(C::Pw)), get_text(ctl(C::Again)));
    move |w: &mut Wizard| match w.step {
        Step::Address => {
            w.network = network;
            w.allow_remote = allow;
            w.ip = ip.trim().to_owned();
        }
        Step::Port => w.port = port.trim().to_owned(),
        Step::User => {
            w.user = user.trim().to_owned();
            w.password = pw;
            w.again = again;
        }
        _ => {}
    }
}

fn next_clicked(hwnd: HWND) {
    let Some(c) = controls() else { return };
    let fill = read_fields(&c);
    let outcome = SETUP.with(|s| {
        let mut s = s.try_borrow_mut().ok()?;
        let st = s.as_mut()?;
        if st.wiz.step == Step::Summary {
            return Some(Err(None));
        }
        fill(&mut st.wiz);
        let was_browser = st.wiz.step == Step::Browser;
        Some(match st.wiz.next(&st.paths) {
            Ok(()) => Ok((was_browser, st.shared.clone())),
            Err(e) => Err(Some(e)),
        })
    });
    match outcome {
        Some(Ok((saved, shared))) => {
            if saved && let Some(sh) = shared {
                // the running gateway takes the new settings for the next browser
                if let Err(e) = sh.reload_config() {
                    tracing::warn!("setup: {e:#}");
                }
            }
            show_step(None);
        }
        // Close on the summary
        Some(Err(None)) => {
            // SAFETY: our own window
            unsafe { DestroyWindow(hwnd) };
        }
        Some(Err(Some(e))) => show_step(Some(e)),
        None => {}
    }
}

fn back_clicked() {
    let Some(c) = controls() else { return };
    let fill = read_fields(&c);
    SETUP.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut()
            && let Some(st) = s.as_mut()
        {
            fill(&mut st.wiz);
            st.wiz.back();
        }
    });
    show_step(None);
}

fn copy_clicked(hwnd: HWND) {
    let text = SETUP.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|s| s.as_ref().and_then(|s| s.wiz.done.as_ref().map(copy_text)))
    });
    let (Some(text), Some(c)) = (text, controls()) else {
        return;
    };
    let said = if super::copy_to_clipboard(hwnd, &text) {
        "Copied."
    } else {
        "Copy did not work, select the text above."
    };
    set_text(c[C::Copied as usize], said);
}

/// The network radio switches the ip field on and off at once.
fn radio_clicked() {
    let Some(c) = controls() else { return };
    // SAFETY: check state of our own button
    let on = unsafe { SendMessageW(c[C::Network as usize], BM_GETCHECK, 0, 0) } == 1;
    for x in [C::IpLabel, C::Ip, C::Remote, C::Warning] {
        // SAFETY: our own child
        unsafe { EnableWindow(c[x as usize], i32::from(on)) };
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = w & 0xffff;
            if (w >> 16) as u32 != BN_CLICKED {
                return 0;
            }
            match id {
                IDOK => next_clicked(hwnd),
                IDCANCEL => {
                    // SAFETY: our own window
                    unsafe { DestroyWindow(hwnd) };
                }
                i if i == ID_BASE + C::Next as usize => next_clicked(hwnd),
                i if i == ID_BASE + C::Back as usize => back_clicked(),
                i if i == ID_BASE + C::Cancel as usize => {
                    // SAFETY: our own window
                    unsafe { DestroyWindow(hwnd) };
                }
                i if i == ID_BASE + C::Copy as usize => copy_clicked(hwnd),
                i if i == ID_BASE + C::Local as usize || i == ID_BASE + C::Network as usize => {
                    radio_clicked()
                }
                _ => {}
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            let error = controls().map(|c| c[C::Error as usize]);
            let hdc = w as HDC;
            // SAFETY: wparam is the dc of the static control for this message
            unsafe {
                SetBkMode(hdc, TRANSPARENT as i32);
                if error == Some(l as HWND) {
                    SetTextColor(hdc, 0x0000_20c4); // a dark red, bgr
                }
                GetSysColorBrush(COLOR_BTNFACE) as LRESULT
            }
        }
        WM_CLOSE => {
            // SAFETY: our own window
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            let blocking = SETUP.with(|s| {
                s.try_borrow_mut()
                    .ok()
                    .and_then(|mut s| s.take())
                    .is_some_and(|s| s.blocking)
            });
            if blocking {
                // SAFETY: ends the loop of run_blocking
                unsafe { PostQuitMessage(0) };
            }
            0
        }
        // SAFETY: default handling of everything else
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
