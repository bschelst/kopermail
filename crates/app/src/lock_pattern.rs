// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Unlock with a pattern on a 3 by 3 grid of dots, next to the pin (the pin stays the way
//! back in). Press on a dot, move over the others, let go: like on a phone. The pattern is
//! kept as an argon2 hash, the same as the pin.

use lang::tr;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, MouseButton, ParentElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// one cell of the grid, the dot sits in its middle
const CELL: f32 = 64.;
const DOT: f32 = 16.;
const DOT_ON: f32 = 26.;

/// Which grid is drawn on: the lock screen, or the one in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grid {
    Unlock,
    Setup,
}

/// Settings: the current pin, then the pattern twice.
pub(crate) struct PatternForm {
    pin: Entity<InputState>,
    /// the first drawing, waiting for the second
    first: Option<Vec<u8>>,
    /// drawn twice the same: Save keeps it
    confirmed: Option<Vec<u8>>,
    note: Option<String>,
    error: Option<String>,
}

impl Shell {
    fn pattern_start(&mut self, grid: Grid, dot: u8, cx: &mut Context<Self>) {
        self.lock.drawing = Some(grid);
        self.lock.pattern = vec![dot];
        cx.notify();
    }

    fn pattern_enter(&mut self, grid: Grid, dot: u8, cx: &mut Context<Self>) {
        let pattern = &mut self.lock.pattern;
        if self.lock.drawing == Some(grid) && !pattern.contains(&dot) && pattern.len() < 9 {
            pattern.push(dot);
            cx.notify();
        }
    }

    fn pattern_end(&mut self, grid: Grid, cx: &mut Context<Self>) {
        if self.lock.drawing != Some(grid) {
            return;
        }
        self.lock.drawing = None;
        let dots = std::mem::take(&mut self.lock.pattern);
        match grid {
            Grid::Unlock => self.unlock_with_pattern(&dots, cx),
            Grid::Setup => self.setup_pattern_step(dots),
        }
        cx.notify();
    }

    fn unlock_with_pattern(&mut self, dots: &[u8], cx: &mut Context<Self>) {
        // a tap on one dot is no try
        if dots.len() < 2 || self.unlock_waits(cx) {
            return;
        }
        let ok = self
            .settings
            .lock
            .pattern_hash
            .as_deref()
            .is_some_and(|h| vault::pin::check_pattern(dots, h));
        if ok {
            self.unlocked(cx);
        } else {
            self.unlock_failed("pattern", cx);
        }
    }

    /// Settings: the first drawing is kept, the second must be the same, then it is saved.
    fn setup_pattern_step(&mut self, dots: Vec<u8>) {
        let Some(form) = self.lock.pattern_form.as_mut() else {
            return;
        };
        form.error = None;
        if !vault::pin::valid_pattern(&dots) {
            form.error = Some(tr!(
                "Link at least {n} dots, each once",
                n = vault::pin::MIN_PATTERN
            ));
            return;
        }
        form.confirmed = None;
        match form.first.take() {
            None => {
                form.first = Some(dots);
                form.note = Some(tr!("Draw it once more").into());
            }
            Some(first) if first != dots => {
                form.note = None;
                form.error = Some(tr!("Not the same pattern, draw it again from the start").into());
            }
            Some(_) => {
                form.confirmed = Some(dots);
                form.note = Some(tr!("The same pattern twice. Press Save pattern to keep it.").into());
            }
        }
    }

    fn form_pin_ok(&self, cx: &gpui::App) -> bool {
        let Some(f) = &self.lock.pattern_form else {
            return false;
        };
        self.settings
            .lock
            .pin_hash
            .as_deref()
            .is_some_and(|h| vault::pin::check_pin(f.pin.read(cx).value().as_ref(), h))
    }

    fn save_pattern(&mut self, cx: &mut Context<Self>) {
        let Some(dots) = self
            .lock
            .pattern_form
            .as_ref()
            .and_then(|f| f.confirmed.clone())
        else {
            if let Some(f) = self.lock.pattern_form.as_mut() {
                f.error = Some(tr!("Draw the pattern twice first").into());
            }
            cx.notify();
            return;
        };
        if !self.form_pin_ok(cx) {
            if let Some(f) = self.lock.pattern_form.as_mut() {
                f.note = None;
                f.error = Some(tr!("The PIN is not right").into());
            }
            return;
        }
        match vault::pin::hash_pattern(&dots) {
            Ok(h) => {
                self.update_settings(move |s| s.lock.pattern_hash = Some(h), cx);
                self.lock.pattern_form = None;
                self.notice = Some(tr!("Pattern set, the PIN still works too").into());
            }
            Err(e) => {
                if let Some(f) = self.lock.pattern_form.as_mut() {
                    f.error = Some(e);
                }
            }
        }
    }

    fn remove_pattern(&mut self, cx: &mut Context<Self>) {
        if !self.form_pin_ok(cx) {
            if let Some(f) = self.lock.pattern_form.as_mut() {
                f.error = Some(tr!("The PIN is not right").into());
            }
            cx.notify();
            return;
        }
        self.update_settings(|s| s.lock.pattern_hash = None, cx);
        self.lock.pattern_form = None;
        self.notice = Some(tr!("Pattern removed, unlock with the PIN").into());
        cx.notify();
    }

    pub(crate) fn open_pattern_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pin = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr!("Your PIN"))
        });
        pin.update(cx, |s, cx| s.focus(window, cx));
        self.lock.pattern_form = Some(PatternForm {
            pin,
            first: None,
            confirmed: None,
            note: Some(tr!("Enter your PIN, then draw the pattern twice").into()),
            error: None,
        });
        cx.notify();
    }

    /// The 3 by 3 grid. The dots light up as they are linked; no numbers, so nobody reads
    /// the order over your shoulder.
    pub(crate) fn pattern_grid(
        &self,
        grid: Grid,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let drawing = self.lock.drawing == Some(grid);
        let mut rows = v_flex()
            .id(match grid {
                Grid::Unlock => "pattern-unlock",
                Grid::Setup => "pattern-setup",
            })
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(p.border)
            // let go anywhere, also past the grid: the drawing ends
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.pattern_end(grid, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.pattern_end(grid, cx)),
            );
        for row in 0..3u8 {
            let mut line = h_flex();
            for col in 0..3u8 {
                let dot = row * 3 + col + 1;
                let on = drawing && self.lock.pattern.contains(&dot);
                let size = if on { DOT_ON } else { DOT };
                line = line.child(
                    div()
                        .id((
                            "pattern-dot",
                            usize::from(dot) + if grid == Grid::Setup { 10 } else { 0 },
                        ))
                        .size(px(CELL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.pattern_start(grid, dot, cx)),
                        )
                        .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                            if e.pressed_button == Some(MouseButton::Left) {
                                this.pattern_enter(grid, dot, cx);
                            }
                        }))
                        .child(
                            div()
                                .size(px(size))
                                .rounded_full()
                                .border_2()
                                .border_color(if on { p.accent } else { p.muted })
                                .when(on, |d| d.bg(p.accent)),
                        ),
                );
            }
            rows = rows.child(line);
        }
        div().flex().justify_center().child(rows)
    }

    /// Settings, Lock: the pattern row and its form (only with a pin).
    pub(crate) fn pattern_settings(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        use crate::ui;
        let has = self.settings.lock.has_pattern();
        let mut out = v_flex().child(ui::row(
            tr!("Pattern"),
            Some(if has {
                tr!("Unlock by drawing a pattern; the PIN still works")
            } else {
                tr!("Draw a pattern on 9 dots to unlock, next to the PIN")
            }),
            Button::new("pattern-set")
                .label(if has {
                    tr!("Change or remove pattern")
                } else {
                    tr!("Set a pattern")
                })
                .small()
                .outline()
                .on_click(cx.listener(|this, _, window, cx| this.open_pattern_form(window, cx))),
            p,
        ));
        let Some(f) = &self.lock.pattern_form else {
            return out;
        };
        let form = v_flex()
            .gap_2()
            .p_3()
            .w_full()
            .border_1()
            .border_color(p.border)
            .child(ui::caption(
                tr!(
                    "Link at least {n} of the 9 dots, each once. A longer pattern is harder to guess.",
                    n = vault::pin::MIN_PATTERN
                ),
                p,
            ))
            .child(Input::new(&f.pin))
            .child(self.pattern_grid(Grid::Setup, p, cx))
            .children(f.note.clone().map(|n| div().text_sm().text_color(p.muted).child(n)))
            .children(f.error.clone().map(|e| div().text_sm().text_color(p.danger).child(e)))
            .child(
                h_flex()
                    .flex_row_reverse()
                    .justify_start()
                    .gap_2()
                    .child(
                        Button::new("pattern-save")
                            .label(tr!("Save pattern"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_pattern(cx))),
                    )
                    .when(has, |d| {
                        d.child(
                            Button::new("pattern-remove")
                                .label(tr!("Remove pattern"))
                                .small()
                                .danger().outline()
                                .on_click(cx.listener(|this, _, _, cx| this.remove_pattern(cx))),
                        )
                    })
                    .child(
                        Button::new("pattern-cancel")
                            .label(tr!("Cancel"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lock.pattern_form = None;
                                cx.notify();
                            })),
                    ),
            );
        out = out.child(form);
        out
    }
}
