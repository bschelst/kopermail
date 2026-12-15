// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The unread count on the icon in the task bar or dock. Linux: the launcher signal of
//! Unity, that KDE Plasma, the Ubuntu dock and Dash to Dock listen to. On a desktop that
//! does not know it nothing happens. The count goes away by itself when we are gone from
//! the session bus. macos: the badge of the dock tile. windows: a overlay icon on the
//! task bar button (badge_win.rs).

use gpui::{App, Entity};

use crate::state::Shell;

/// The unread mails of all inboxes now, 0 when the setting is off.
fn count(s: &Shell) -> u32 {
    if !s.settings.notifications.badge {
        return 0;
    }
    let own = s
        .inbox_id
        .as_ref()
        .and_then(|id| s.folders.iter().find(|f| &f.id == id))
        .map_or(0, |f| f.unread);
    s.others.iter().fold(own, |n, o| n.saturating_add(o.unread_count))
}

/// Follow the unread count, from the start of the app.
#[cfg(target_os = "linux")]
pub(crate) fn start(shell: &Entity<Shell>, cx: &mut App) {
    let (tx, rx) = std::sync::mpsc::channel::<u32>();
    let started = std::thread::Builder::new().name("badge".into()).spawn(move || {
        if let Err(e) = run(&rx) {
            tracing::debug!("no count on the icon: {e}");
        }
    });
    if let Err(e) = started {
        tracing::warn!("no thread for the count on the icon: {e}");
        return;
    }
    let mut last = None;
    let mut tell = move |n: u32| {
        // the shell redraws often, only a other number goes out
        if last != Some(n) {
            last = Some(n);
            let _ = tx.send(n);
        }
    };
    tell(count(shell.read(cx)));
    cx.observe(shell, move |shell, cx| tell(count(shell.read(cx)))).detach();
}

/// macos: the red number on the dock icon. The observe runs on the main thread, where
/// appkit wants it.
#[cfg(target_os = "macos")]
pub(crate) fn start(shell: &Entity<Shell>, cx: &mut App) {
    let mut last = None;
    let mut tell = move |n: u32| {
        if last != Some(n) {
            last = Some(n);
            set_dock_badge(n);
        }
    };
    tell(count(shell.read(cx)));
    cx.observe(shell, move |shell, cx| tell(count(shell.read(cx)))).detach();
}

#[cfg(target_os = "macos")]
fn set_dock_badge(n: u32) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else {
        tracing::debug!("dock badge: not on the main thread");
        return;
    };
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    let label = badge_text(n).map(|t| NSString::from_str(&t));
    tile.setBadgeLabel(label.as_deref());
}

#[cfg(windows)]
pub(crate) fn start(shell: &Entity<Shell>, cx: &mut App) {
    // set_overlay keeps track itself what is on the button and when, it is cheap to call
    let tell = |n: u32| {
        crate::badge_win::set_overlay(n);
    };
    tell(count(shell.read(cx)));
    cx.observe(shell, move |shell, cx| tell(count(shell.read(cx)))).detach();
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn start(_: &Entity<Shell>, _: &mut App) {
    let _ = count;
}

/// What the icon shows: nothing for 0, a big count gets cut like outlook does.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn badge_text(n: u32) -> Option<String> {
    match n {
        0 => None,
        1..=99 => Some(n.to_string()),
        _ => Some("99+".into()),
    }
}

/// The desktop file of this app, as the task bar knows it.
#[cfg(target_os = "linux")]
fn app_uri(flatpak: Option<&str>) -> String {
    format!("application://{}.desktop", flatpak.unwrap_or(settings::APP_NAME))
}

#[cfg(target_os = "linux")]
fn run(counts: &std::sync::mpsc::Receiver<u32>) -> zbus::Result<()> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let bus = zbus::blocking::Connection::session()?;
    let uri = app_uri(std::env::var("FLATPAK_ID").ok().as_deref());
    while let Ok(mut n) = counts.recv() {
        // only the newest one
        while let Ok(newer) = counts.try_recv() {
            n = newer;
        }
        let props: HashMap<&str, Value> = HashMap::from([
            ("count", Value::from(i64::from(n))),
            ("count-visible", Value::from(n > 0)),
        ]);
        bus.emit_signal(
            None::<&str>,
            "/com/canonical/unity/launcherentry/kopermail",
            "com.canonical.Unity.LauncherEntry",
            "Update",
            &(uri.as_str(), props),
        )?;
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn the_icon_is_found_by_its_desktop_file() {
        assert_eq!(super::app_uri(None), "application://kopermail.desktop");
        assert_eq!(
            super::app_uri(Some("io.github.bschelst.Kopermail")),
            "application://io.github.bschelst.Kopermail.desktop"
        );
    }
}
