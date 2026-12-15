//! "Open .eml files with Kopermail": makes Kopermail the program a double click on an
//! .eml starts. Linux asks and sets it with xdg-mime (a process, so in the back).
//! Elsewhere the row says how to do it with Open with.

use gpui::{Context, Div};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

#[cfg(target_os = "linux")]
const DESKTOP_FILE: &str = "kopermail.desktop";
#[cfg(target_os = "linux")]
const EML_TYPE: &str = "message/rfc822";

/// is Kopermail now the program for .eml files
#[cfg(target_os = "linux")]
fn is_default() -> bool {
    std::process::Command::new("xdg-mime")
        .args(["query", "default", EML_TYPE])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == DESKTOP_FILE)
}

#[cfg(target_os = "linux")]
fn make_default() -> Result<(), String> {
    let out = std::process::Command::new("xdg-mime")
        .args(["default", DESKTOP_FILE, EML_TYPE])
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("xdg-mime did not run: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().chars().take(200).collect())
    }
}

impl Shell {
    /// when General opens: ask once in the back what opens .eml now
    pub(super) fn check_eml_default(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        {
            if self.demo {
                return;
            }
            let task = self.rt.spawn_blocking(is_default);
            cx.spawn(async move |this, cx| {
                let on = task.await.unwrap_or(false);
                let _ = this.update(cx, |s, cx| {
                    s.eml_default = Some(on);
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_os = "linux"))]
        let _ = cx;
    }

    pub(super) fn eml_default_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let label = "Open .eml files with Kopermail";
        if !cfg!(target_os = "linux") {
            return ui::row(
                label,
                Some("Right click an .eml file, Open with, pick Kopermail and keep it as the default"),
                gpui::div(),
                p,
            );
        }
        let on = self.eml_default == Some(true);
        let button = Button::new("eml-default")
            .label(if on { "Kopermail opens them" } else { "Use Kopermail" })
            .small()
            .outline()
            .disabled(on || self.demo)
            .on_click(cx.listener(|this, _, _, cx| this.set_eml_default(cx)));
        ui::row(
            label,
            Some("A double click on a saved mail shows it here, read only, with its files"),
            button,
            p,
        )
    }

    fn set_eml_default(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        {
            let task = self.rt.spawn_blocking(|| make_default().map(|()| is_default()));
            cx.spawn(async move |this, cx| {
                let out = task.await.map_err(|e| e.to_string()).and_then(|r| r);
                let _ = this.update(cx, |s, cx| {
                    match out {
                        Ok(true) => {
                            s.eml_default = Some(true);
                            s.notice = Some("Kopermail now opens .eml files".into());
                        }
                        Ok(false) => s.notice = Some("The desktop did not take Kopermail for .eml files".into()),
                        Err(e) => s.notice = Some(format!("Could not set the program for .eml files: {e}")),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_os = "linux"))]
        let _ = cx;
    }
}
