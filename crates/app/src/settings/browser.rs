// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The browser of the session on the General page: a list of the ones found, or a
//! file of your own. A picked file must exist and be a program.

use lang::tr;
use std::path::{Path, PathBuf};

use gpui::{Context, Div, ParentElement, Styled as _};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// Ok with the path when it is a file we can start, else what is wrong with it.
pub(crate) fn check_browser(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(tr!("Pick the full path of the browser").into());
    }
    // a mac app is a folder: the program is inside it
    let program = app_bundle_program(path);
    let path = program.as_deref().unwrap_or(path);
    let meta = std::fs::metadata(path).map_err(|_| tr!("{path} does not exist", path = path.display()))?;
    if !meta.is_file() {
        return Err(tr!("{path} is not a file", path = path.display()));
    }
    if !is_program(path, &meta) {
        return Err(tr!("{path} is not a program", path = path.display()));
    }
    Ok(path.to_path_buf())
}

/// "Google Chrome.app" picked on a mac: its program in Contents/MacOS, the one with
/// the name of the app, else the only file there. None for anything else.
fn app_bundle_program(path: &Path) -> Option<PathBuf> {
    let is_app = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));
    if !is_app || !path.is_dir() {
        return None;
    }
    let macos = path.join("Contents").join("MacOS");
    if let Some(stem) = path.file_stem() {
        let named = macos.join(stem);
        if named.is_file() {
            return Some(named);
        }
    }
    let mut files = std::fs::read_dir(&macos)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file());
    let only = files.next()?;
    files.next().is_none().then_some(only)
}

#[cfg(unix)]
fn is_program(_path: &Path, meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_program(path: &Path, _meta: &std::fs::Metadata) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

impl Shell {
    /// The dropdown with Automatic, the browsers found, and a file of your own.
    pub(super) fn browser_picker(&self, cx: &mut Context<Self>) -> Div {
        let g = &self.settings.general;
        let found = session::find_browser(g.browser.as_deref());
        let tip = found.as_ref().map(|f| f.display().to_string());
        let full = match (&g.browser, found) {
            (Some(path), _) => path.display().to_string(),
            // only the name of the program, the whole path is in the tooltip
            (None, Some(found)) => tr!(
                "Automatic ({name})",
                name = found.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            ),
            (None, None) => tr!("Automatic (none found)").to_string(),
        };
        // a long path made the row wider than the dialog, cut in the middle + tooltip
        let shown = crate::ui::middle_ellipsis(&full, 34);
        let this = cx.entity().downgrade();
        let pick = Button::new("browser-pick")
            .label(shown)
            .tooltip(tip.unwrap_or(full))
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let menu = menu.item(PopupMenuItem::new(tr!("Automatic")).on_click(move |_, _, cx| {
                    let _ = t.update(cx, |s, cx| {
                        s.update_settings(|st| st.general.browser = None, cx)
                    });
                }));
                // only looked up when the list opens, not on every frame
                session::find_browsers()
                    .into_iter()
                    .fold(menu, |menu, path| {
                        let t = this.clone();
                        let label = path.display().to_string();
                        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let path = path.clone();
                            let _ = t.update(cx, |s, cx| s.set_browser(&path, cx));
                        }))
                    })
            });
        h_flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(pick)
            .child(
                Button::new("browser-file")
                    .label(tr!("Choose file..."))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.choose_browser_file(cx))),
            )
    }

    fn set_browser(&mut self, path: &Path, cx: &mut Context<Self>) {
        match check_browser(path) {
            Ok(ok) => self.update_settings(move |st| st.general.browser = Some(ok), cx),
            Err(e) => self.notice = Some(tr!("Browser not changed: {e}", e = e)),
        }
        cx.notify();
    }

    fn choose_browser_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Use this browser").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut files))) = rx.await
                && let Some(file) = files.pop()
            {
                let _ = this.update(cx, |s, cx| s.set_browser(&file, cx));
            }
        })
        .detach();
    }

    /// the row on the General page
    pub(super) fn browser_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        ui::row(
            tr!("Session browser"),
            Some(tr!("Chromium, Chrome, Edge or Brave. Automatic takes the first one found")),
            self.browser_picker(cx),
            p,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_path_is_refused() {
        assert!(check_browser(Path::new("chrome")).is_err());
    }

    #[test]
    fn missing_file_is_refused() {
        // absolute on every system: "/no/such" has no drive on windows, so it was
        // refused as relative there and the test failed
        let path = std::env::temp_dir()
            .join("no-such-dir-kopermail")
            .join("browser-xyz");
        let e = check_browser(&path).unwrap_err();
        assert!(e.contains("does not exist"), "{e}");
    }

    #[test]
    fn a_mac_app_gives_its_program() {
        let root = std::env::temp_dir().join(format!("kopermail-app-{}", std::process::id()));
        let named = root.join("Google Chrome.app");
        let macos = named.join("Contents").join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("Google Chrome"), b"x").unwrap();
        std::fs::write(macos.join("helper"), b"x").unwrap();
        assert_eq!(app_bundle_program(&named), Some(macos.join("Google Chrome")));
        // an other name inside: the only file there
        let other = root.join("Brave.app");
        let om = other.join("Contents").join("MacOS");
        std::fs::create_dir_all(&om).unwrap();
        std::fs::write(om.join("Brave Browser"), b"x").unwrap();
        assert_eq!(app_bundle_program(&other), Some(om.join("Brave Browser")));
        // two files and none with the name: no guess
        std::fs::write(om.join("crashpad"), b"x").unwrap();
        assert_eq!(app_bundle_program(&other), None);
        // no .app, or a file: nothing
        assert_eq!(app_bundle_program(&root), None);
        assert_eq!(app_bundle_program(&macos.join("helper")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_is_refused() {
        let dir = std::env::temp_dir();
        let e = check_browser(&dir).unwrap_err();
        assert!(e.contains("not a file"));
    }

    #[cfg(unix)]
    #[test]
    fn needs_the_execute_bit() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("kopermail-browser-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("browser");
        std::fs::write(&file, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(check_browser(&file).unwrap_err().contains("not a program"));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(check_browser(&file).unwrap(), file);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
