// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only
//! "Open .eml files with Kopermail": makes Kopermail the program a double click on an
//! .eml starts, per system in file_assoc (a process or the registry, so in the back).

use lang::tr;
use gpui::{Context, Div};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    /// when General opens: ask once in the back what opens .eml now
    pub(super) fn check_eml_default(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let task = self.rt.spawn_blocking(crate::file_assoc::is_default);
        cx.spawn(async move |this, cx| {
            let on = task.await.unwrap_or(false);
            let _ = this.update(cx, |s, cx| {
                s.eml_default = Some(on);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn eml_default_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let on = self.eml_default == Some(true);
        let button = Button::new("eml-default")
            .label(if on { tr!("Kopermail opens them") } else { tr!("Use Kopermail") })
            .small()
            .outline()
            .disabled(on || self.demo)
            .on_click(cx.listener(|this, _, _, cx| this.set_eml_default(cx)));
        let tip = if cfg!(windows) {
            tr!("Opens Default apps, pick Kopermail there for .eml (and for mail links)")
        } else {
            tr!("A double click on a saved mail shows it here, read only, with its files")
        };
        ui::row(tr!("Open .eml files with Kopermail"), Some(tip), button, p)
    }

    fn set_eml_default(&mut self, cx: &mut Context<Self>) {
        use crate::file_assoc::Made;
        let task = self.rt.spawn_blocking(crate::file_assoc::make_default);
        cx.spawn(async move |this, cx| {
            let out = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                match out {
                    Ok(Made::Done) => {
                        s.eml_default = Some(true);
                        s.notice = Some(tr!("Kopermail now opens .eml files").into());
                    }
                    // the row asks again the next time General opens
                    Ok(Made::UserPicks) => {
                        s.eml_default = None;
                        s.notice = Some(tr!("Pick Kopermail for .eml in Default apps").into());
                    }
                    Err(e) => s.notice = Some(tr!("Could not set the program for .eml files: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
