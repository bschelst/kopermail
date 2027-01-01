// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Where the Join button of a Teams meeting goes, and where Rusty Teams is when it is
//! not found by itself (on windows it is one file that can be in any folder).

use lang::tr;
use std::path::Path;

use gpui::{Context, Div, ParentElement, StatefulInteractiveElement as _, Styled as _, div};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use settings::TeamsOpen;

use crate::state::Shell;
use crate::teams_app;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    /// The choice, with under it if that program is there.
    pub(super) fn teams_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let now = self.settings.general.teams_meetings;
        let picked = self.settings.general.teams_program.as_deref();
        let mut choice = div().flex().flex_wrap().justify_end().gap_1();
        for (key, label, how) in [
            ("teams-rusty", tr!("Rusty Teams"), TeamsOpen::RustyTeams),
            ("teams-app", tr!("Microsoft Teams"), TeamsOpen::TeamsApp),
            ("teams-browser", tr!("Browser"), TeamsOpen::Browser),
        ] {
            choice = choice.child(ui::segment(key, label, p, now == how).on_click(cx.listener(
                move |this, _, _, cx| this.update_settings(|s| s.general.teams_meetings = how, cx),
            )));
        }
        let status = teams_app::status(now, picked);
        let row = ui::row(tr!("Join Teams meetings in"), Some(status), choice, p);
        // found by itself: nothing to choose
        if now != TeamsOpen::RustyTeams || (picked.is_none() && teams_app::found(now, None)) {
            return row;
        }
        div().flex().flex_col().child(row).child(self.teams_program_row(p, cx))
    }

    fn teams_program_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let picked = self.settings.general.teams_program.as_ref();
        let full = picked.map(|f| f.display().to_string());
        let shown = full.as_deref().map(|f| ui::middle_ellipsis(f, 48));
        let mut buttons = div().flex().flex_wrap().justify_end().gap_2().child(
            Button::new("teams-file")
                .label(tr!("Choose file..."))
                .tooltip(full.unwrap_or_else(|| tr!("Where Rusty Teams is on this computer").into()))
                .small()
                .outline()
                .on_click(cx.listener(|this, _, _, cx| this.choose_teams_file(cx))),
        );
        if picked.is_some() {
            buttons = buttons.child(
                Button::new("teams-auto")
                    .label(tr!("Find it automatically"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(|s| s.general.teams_program = None, cx);
                        teams_app::forget_found();
                        cx.notify();
                    })),
            );
        }
        let gone = picked.is_some_and(|f| teams_app::check_program(f).is_err());
        let desc = match shown {
            Some(f) if gone => tr!("{path} is not there any more, choose it again", path = f),
            Some(f) => f,
            None => tr!("Not found by itself, choose the program").into(),
        };
        ui::row(tr!("Rusty Teams program"), Some(&desc), buttons, p)
    }

    fn choose_teams_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Use this program").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut files))) = rx.await
                && let Some(file) = files.pop()
            {
                let _ = this.update(cx, |s, cx| s.set_teams_program(&file, cx));
            }
        })
        .detach();
    }

    fn set_teams_program(&mut self, path: &Path, cx: &mut Context<Self>) {
        match teams_app::check_program(path) {
            Ok(ok) => {
                self.update_settings(move |s| s.general.teams_program = Some(ok), cx);
                teams_app::forget_found();
            }
            Err(e) => self.notice = Some(tr!("Rusty Teams not changed: {e}", e = e)),
        }
        cx.notify();
    }
}
