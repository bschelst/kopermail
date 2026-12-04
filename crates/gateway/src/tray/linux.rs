// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tray on linux: StatusNotifierItem over d-bus (KDE, GNOME with the appindicator
//! extension, most other desktops). ksni runs its own thread; this one sleeps until a
//! click, a status change or the shutdown wakes it, and then pushes a new menu.

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use ksni::blocking::TrayMethods as _;
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{Category, Icon, MenuItem, Status as ItemStatus, ToolTip};

use super::{Cmd, Ctx, Entry, Model};
use crate::icon::{self, Look};

const SIZES: [u32; 3] = [22, 32, 64];
/// the menu is looked at again after this without a change: the "connected for" times
const REFRESH: Duration = Duration::from_secs(30);

/// What wakes the tray thread.
enum Ev {
    Click(Cmd),
    Changed,
    Quit,
}

struct Item {
    model: Model,
    events: Sender<Ev>,
}

/// ARGB32 big endian, the way the protocol wants it.
fn render(look: Look) -> Vec<Icon> {
    SIZES
        .iter()
        .filter_map(|&s| {
            let rgba = icon::rgba(look, s)?;
            Some(Icon {
                width: s as i32,
                height: s as i32,
                data: rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[3], p[0], p[1], p[2]])
                    .collect(),
            })
        })
        .collect()
}

/// The desktop asks for the icon often; decode and scale only once per look.
fn pixmaps(look: Look) -> Vec<Icon> {
    static CACHE: [OnceLock<Vec<Icon>>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let slot = match look {
        Look::Idle => 0,
        Look::Active => 1,
        Look::Error => 2,
    };
    CACHE[slot].get_or_init(|| render(look)).clone()
}

fn clicked(cmd: &Cmd) -> Box<dyn Fn(&mut Item) + Send> {
    let cmd = cmd.clone();
    Box::new(move |item: &mut Item| {
        let _ = item.events.send(Ev::Click(cmd.clone()));
    })
}

fn to_items(entries: &[Entry]) -> Vec<MenuItem<Item>> {
    entries
        .iter()
        .map(|e| match e {
            Entry::Info(text) => StandardItem {
                label: text.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            Entry::Action {
                label,
                cmd,
                enabled,
            } => StandardItem {
                label: label.clone(),
                enabled: *enabled,
                activate: clicked(cmd),
                ..Default::default()
            }
            .into(),
            Entry::Check {
                label,
                checked,
                enabled,
                cmd,
            } => CheckmarkItem {
                label: label.clone(),
                checked: *checked,
                enabled: *enabled,
                activate: clicked(cmd),
                ..Default::default()
            }
            .into(),
            Entry::Sub { label, entries } => SubMenu {
                label: label.clone(),
                submenu: to_items(entries),
                ..Default::default()
            }
            .into(),
            Entry::Separator => MenuItem::Separator,
        })
        .collect()
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "kopermail-gateway".into()
    }
    fn title(&self) -> String {
        "kopermail-gateway".into()
    }
    fn category(&self) -> Category {
        Category::ApplicationStatus
    }
    fn status(&self) -> ItemStatus {
        match self.model.look {
            Look::Error => ItemStatus::NeedsAttention,
            _ => ItemStatus::Active,
        }
    }
    fn icon_pixmap(&self) -> Vec<Icon> {
        pixmaps(self.model.look)
    }
    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.model.tooltip.clone(),
            ..Default::default()
        }
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        to_items(&self.model.entries)
    }
}

/// A task on the runtime that turns status changes and the shutdown into events for
/// this thread, so it never has to poll.
fn forward(ctx: &Ctx, events: Sender<Ev>) -> tokio::task::JoinHandle<()> {
    let mut changes = ctx.shared.status.subscribe();
    let mut quit = ctx.shutdown.subscribe();
    ctx.rt.spawn(async move {
        loop {
            tokio::select! {
                r = changes.changed() => {
                    if r.is_err() || events.send(Ev::Changed).is_err() {
                        break;
                    }
                }
                _ = async { let _ = quit.wait_for(|q| *q).await; } => {
                    let _ = events.send(Ev::Quit);
                    break;
                }
            }
        }
    })
}

pub fn run(ctx: Ctx) -> bool {
    let (events, rx): (Sender<Ev>, Receiver<Ev>) = channel();
    let mut shown = ctx.model();
    let handle = match (Item {
        model: shown.clone(),
        events: events.clone(),
    })
    .spawn()
    {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!("no tray icon on this desktop: {e}");
            return false;
        }
    };
    let forwarder = forward(&ctx, events);
    loop {
        match rx.recv_timeout(REFRESH) {
            Ok(Ev::Click(cmd)) => ctx.click(&cmd),
            Ok(Ev::Changed) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Ev::Quit) | Err(RecvTimeoutError::Disconnected) => break,
        }
        // a burst of changes (a browser that starts) gives one new menu
        let mut quit = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Ev::Click(cmd) => ctx.click(&cmd),
                Ev::Changed => {}
                Ev::Quit => quit = true,
            }
        }
        if quit {
            break;
        }
        let model = ctx.model();
        if model != shown {
            shown = model.clone();
            handle.update(|item| item.model = model);
        }
    }
    forwarder.abort();
    handle.shutdown().wait();
    true
}
