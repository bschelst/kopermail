// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tray on windows and mac with tray-icon. It needs the event loop of the main thread:
//! a small message pump here, it sleeps in the OS between events (no busy loop).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use super::{Cmd, Ctx, Entry, Model};
use crate::icon::{self, Look};

const SIZE: u32 = 32;
/// the pump wakes at once for a click (a os message); this is only for status changes
const PUMP: Duration = Duration::from_millis(1000);
const REFRESH: Duration = Duration::from_secs(30);

fn make_icon(look: Look) -> Option<Icon> {
    Icon::from_rgba(icon::rgba(look, SIZE)?, SIZE, SIZE).ok()
}

/// The menu items, with the command behind every clickable id.
fn add_entries(
    entries: &[Entry],
    ids: &mut HashMap<String, Cmd>,
    out: &mut Vec<Box<dyn IsMenuItem>>,
) {
    for e in entries {
        // unique: every clickable item adds one to `ids` before the next one gets its id
        let id = format!("i{}", ids.len());
        match e {
            Entry::Info(text) => out.push(Box::new(MenuItem::new(text, false, None))),
            Entry::Action {
                label,
                cmd,
                enabled,
            } => {
                ids.insert(id.clone(), cmd.clone());
                out.push(Box::new(MenuItem::with_id(id, label, *enabled, None)));
            }
            Entry::Check {
                label,
                checked,
                enabled,
                cmd,
            } => {
                ids.insert(id.clone(), cmd.clone());
                out.push(Box::new(CheckMenuItem::with_id(
                    id, label, *enabled, *checked, None,
                )));
            }
            Entry::Sub { label, entries } => {
                let mut items = Vec::new();
                add_entries(entries, ids, &mut items);
                let refs: Vec<&dyn IsMenuItem> = items.iter().map(|b| b.as_ref()).collect();
                let sub = Submenu::new(label, true);
                let _ = sub.append_items(&refs);
                out.push(Box::new(sub));
            }
            Entry::Separator => out.push(Box::new(PredefinedMenuItem::separator())),
        }
    }
}

fn make_menu(model: &Model) -> (Menu, HashMap<String, Cmd>) {
    let mut ids = HashMap::new();
    let mut items = Vec::new();
    add_entries(&model.entries, &mut ids, &mut items);
    let menu = Menu::new();
    let refs: Vec<&dyn IsMenuItem> = items.iter().map(|b| b.as_ref()).collect();
    let _ = menu.append_items(&refs);
    (menu, ids)
}

struct Shown {
    tray: TrayIcon,
    model: Model,
    ids: HashMap<String, Cmd>,
}

impl Shown {
    fn new(model: Model) -> Option<Self> {
        let (menu, ids) = make_menu(&model);
        let tray = TrayIconBuilder::new()
            .with_icon(make_icon(model.look)?)
            .with_tooltip(&model.tooltip)
            .with_menu(Box::new(menu))
            .build()
            .map_err(|e| tracing::warn!("no tray icon: {e}"))
            .ok()?;
        Some(Self { tray, model, ids })
    }

    fn show(&mut self, model: Model) {
        if model == self.model {
            return;
        }
        if model.look != self.model.look {
            let _ = self.tray.set_icon(make_icon(model.look));
        }
        if model.tooltip != self.model.tooltip {
            let _ = self.tray.set_tooltip(Some(&model.tooltip));
        }
        if model.entries != self.model.entries {
            let (menu, ids) = make_menu(&model);
            self.tray.set_menu(Some(Box::new(menu)));
            self.ids = ids;
        }
        self.model = model;
    }
}

pub fn run(ctx: Ctx) -> bool {
    #[cfg(target_os = "macos")]
    let Some(app) = mac::init() else {
        tracing::warn!("no tray: not on the main thread");
        return false;
    };
    let Some(mut shown) = Shown::new(ctx.model()) else {
        return false;
    };
    let mut changes = ctx.shared.status.subscribe();
    let mut last_refresh = Instant::now();
    loop {
        #[cfg(windows)]
        win::pump(PUMP);
        #[cfg(target_os = "macos")]
        mac::pump(&app, PUMP);

        let mut dirty = false;
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if let Some(cmd) = shown.ids.get(&ev.id.0).cloned() {
                ctx.click(&cmd);
                dirty = true;
            }
        }
        if ctx.quitting() {
            break;
        }
        if dirty || changes.has_changed().unwrap_or(false) || last_refresh.elapsed() >= REFRESH {
            changes.mark_unchanged();
            last_refresh = Instant::now();
            // a new native menu only when something is really different
            let model = ctx.model();
            if model != shown.model {
                shown.show(model);
            }
        }
    }
    true
}

#[cfg(windows)]
mod win {
    use std::time::Duration;

    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
        TranslateMessage,
    };

    /// Handle the waiting window messages, then sleep until a new one or `wait`.
    pub fn pump(wait: Duration) {
        // SAFETY: plain win32 message loop calls on this thread's own queue; MSG is a
        // plain struct the calls fill in.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                // tab and enter in the statistics and setup windows
                if super::super::win::dialog_message(&msg) {
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, wait.as_millis() as u32, QS_ALLINPUT);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::time::Duration;

    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSEventMask};
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode};

    /// The app object, without a dock icon (a menu bar item only).
    pub fn init() -> Option<Retained<NSApplication>> {
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        Some(app)
    }

    /// Hand the waiting events to the app, waiting at most `wait` for the first one.
    pub fn pump(app: &NSApplication, wait: Duration) {
        let until = NSDate::dateWithTimeIntervalSinceNow(wait.as_secs_f64());
        // SAFETY: NSDefaultRunLoopMode is a constant NSString from AppKit, always set.
        let mode = unsafe { NSDefaultRunLoopMode };
        let mut deadline = Some(&*until);
        while let Some(ev) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            deadline,
            mode,
            true,
        ) {
            app.sendEvent(&ev);
            // after the first event only take what is there already
            deadline = None;
        }
    }
}
