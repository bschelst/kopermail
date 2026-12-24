// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The screen lock: a pin that hides the whole app (and its mail and compose windows),
//! by hand or after some minutes without mouse or keyboard. It guards the open screen,
//! not the files: those are guarded by the cache key in the system keyring.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// how often the idle time is looked at
const IDLE_CHECK: Duration = Duration::from_secs(15);
/// wrong pins before a wait starts
const FREE_TRIES: u32 = 3;
/// the longest wait after wrong pins
const MAX_WAIT: Duration = Duration::from_secs(300);

pub struct LockState {
    pub locked: bool,
    /// the last mouse move or key press in the main window
    pub last_active: Instant,
    input: Option<Entity<InputState>>,
    _sub: Option<Subscription>,
    error: Option<String>,
    fails: u32,
    wait_until: Option<Instant>,
    /// the form in Settings to set, change or remove the pin
    form: Option<PinForm>,
    /// the dots of the pattern being drawn, and on which grid
    pub(crate) pattern: Vec<u8>,
    pub(crate) drawing: Option<crate::lock_pattern::Grid>,
    /// the form in Settings to set or remove the pattern
    pub(crate) pattern_form: Option<crate::lock_pattern::PatternForm>,
}

/// Current pin (when there is one), the new one twice.
struct PinForm {
    current: Entity<InputState>,
    new: Entity<InputState>,
    again: Entity<InputState>,
    error: Option<String>,
}

impl Default for LockState {
    fn default() -> Self {
        Self {
            locked: false,
            last_active: Instant::now(),
            input: None,
            _sub: None,
            error: None,
            fails: 0,
            wait_until: None,
            form: None,
            pattern: Vec::new(),
            drawing: None,
            pattern_form: None,
        }
    }
}

/// the logo on the lock screen, and in the other windows while locked
const LOGO_BIG: f32 = 72.;
/// the lock card: room for the name and the pattern grid
const CARD_W: f32 = 380.;
const LOGO_SMALL: f32 = 56.;

/// The wait after `fails` wrong pins: none for the first few, then 5 s, 10 s, 20 s...
pub(crate) fn wait_after(fails: u32) -> Option<Duration> {
    let over = fails.checked_sub(FREE_TRIES)?;
    let secs = 5u64.saturating_mul(1u64 << over.min(10));
    Some(Duration::from_secs(secs).min(MAX_WAIT))
}

/// Is the app locked? For the other windows (a mail, a new mail) that only know the shell.
pub(crate) fn is_locked(shell: &WeakEntity<Shell>, cx: &App) -> bool {
    shell.upgrade().is_some_and(|s| s.read(cx).lock.locked)
}

/// The name of a window has the subject in it, also in the taskbar. While locked it is
/// only the name of the app. `hidden` remembers what is set, so it goes once.
pub(crate) fn lock_title(window: &mut Window, hidden: &mut bool, locked: bool, title: &str) {
    if *hidden != locked {
        *hidden = locked;
        window.set_window_title(if locked { settings::APP_NAME } else { title });
    }
}

/// What another window shows while the app is locked.
pub(crate) fn locked_window(p: &Palette) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .bg(p.bg)
        .text_color(p.muted)
        .child(gpui::img(crate::ui::app_logo()).size(px(LOGO_SMALL)))
        .child("Kopermail is locked")
        .into_any_element()
}

impl Shell {
    fn open_pin_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = |label: &str, window: &mut Window, cx: &mut Context<Self>| {
            let label = label.to_owned();
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(label))
        };
        let current = field("Current PIN", window, cx);
        let rule = format!(
            "New PIN ({} to {} digits)",
            vault::pin::MIN_PIN,
            vault::pin::MAX_PIN
        );
        let new = field(&rule, window, cx);
        let again = field("New PIN again", window, cx);
        if self.has_pin() {
            current.update(cx, |s, cx| s.focus(window, cx));
        } else {
            new.update(cx, |s, cx| s.focus(window, cx));
        }
        self.lock.form = Some(PinForm {
            current,
            new,
            again,
            error: None,
        });
        cx.notify();
    }

    /// The current pin of the form is right (or there is no pin yet).
    fn form_current_ok(&self, cx: &App) -> bool {
        let Some(f) = &self.lock.form else {
            return false;
        };
        match self.settings.lock.pin_hash.as_deref() {
            None => true,
            Some(h) => vault::pin::check_pin(f.current.read(cx).value().as_ref(), h),
        }
    }

    fn save_pin(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.lock.form else {
            return;
        };
        let new = f.new.read(cx).value().to_string();
        let again = f.again.read(cx).value().to_string();
        let err = if !self.form_current_ok(cx) {
            Some("The current PIN is not right".to_owned())
        } else if !vault::pin::valid_pin(&new) {
            Some(format!(
                "A PIN is {} to {} digits",
                vault::pin::MIN_PIN,
                vault::pin::MAX_PIN
            ))
        } else if new != again {
            Some("The two new PINs are not the same".to_owned())
        } else {
            None
        };
        if let Some(e) = err {
            if let Some(f) = self.lock.form.as_mut() {
                f.error = Some(e);
            }
            cx.notify();
            return;
        }
        match vault::pin::hash_pin(&new) {
            Ok(h) => {
                self.update_settings(move |s| s.lock.pin_hash = Some(h), cx);
                self.lock.form = None;
                self.notice = Some("PIN set".into());
            }
            Err(e) => {
                if let Some(f) = self.lock.form.as_mut() {
                    f.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    fn remove_pin(&mut self, cx: &mut Context<Self>) {
        if !self.form_current_ok(cx) {
            if let Some(f) = self.lock.form.as_mut() {
                f.error = Some("The current PIN is not right".into());
            }
            cx.notify();
            return;
        }
        self.update_settings(|s| s.lock.pin_hash = None, cx);
        self.lock.form = None;
        self.notice = Some("PIN removed, the app does not lock any more".into());
        cx.notify();
    }

    /// Settings, Lock: the pin, the auto lock, lock at start, lock now.
    pub(crate) fn page_lock(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        use crate::ui;
        let l = &self.settings.lock;
        let has = l.has_pin();
        let mut page = v_flex().child(ui::heading("Lock", p)).child(ui::caption(
            "A PIN hides Kopermail and its windows. It guards the screen, not the files \
             (those are encrypted with the key in the system keyring).",
            p,
        ));
        page = page.child(ui::row(
            "PIN",
            Some(if has { "A PIN is set" } else { "No PIN yet" }),
            h_flex().gap_2().child(
                Button::new("pin-set")
                    .label(if has {
                        "Change or remove PIN"
                    } else {
                        "Set a PIN"
                    })
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.open_pin_form(window, cx))),
            ),
            p,
        ));
        if let Some(f) = &self.lock.form {
            let mut form = v_flex()
                .gap_2()
                .p_3()
                .w_full()
                .border_1()
                .border_color(p.border)
                .child(ui::caption(
                    format!(
                        "A PIN is {} to {} digits, only numbers.",
                        vault::pin::MIN_PIN,
                        vault::pin::MAX_PIN
                    ),
                    p,
                ));
            if has {
                form = form.child(Input::new(&f.current));
            }
            form = form
                .child(Input::new(&f.new))
                .child(Input::new(&f.again))
                .children(
                    f.error
                        .clone()
                        .map(|e| div().text_sm().text_color(p.danger).child(e)),
                )
                .child(
                    // the main action at the right, like the other forms; reversed order,
                    // so Save sits rightmost
                    h_flex()
                        .flex_row_reverse()
                        .justify_start()
                        .gap_2()
                        .child(
                            Button::new("pin-save")
                                .label("Save PIN")
                                .small()
                                .primary()
                                .on_click(cx.listener(|this, _, _, cx| this.save_pin(cx))),
                        )
                        .when(has, |d| {
                            d.child(
                                Button::new("pin-remove")
                                    .label("Remove PIN")
                                    .small()
                                    .danger().outline()
                                    .on_click(cx.listener(|this, _, _, cx| this.remove_pin(cx))),
                            )
                        })
                        .child(
                            Button::new("pin-cancel")
                                .label("Cancel")
                                .small()
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.lock.form = None;
                                    cx.notify();
                                })),
                        ),
                );
            page = page.child(form);
        }
        if !has {
            return page;
        }
        page = page.child(self.pattern_settings(p, cx));
        let mut chips = h_flex().gap_1();
        for (i, mins) in [0u32, 1, 5, 15, 30, 60].into_iter().enumerate() {
            let label = if mins == 0 {
                "Never".to_owned()
            } else {
                format!("{mins} min")
            };
            chips = chips.child(
                ui::chip(("lock-after", i), label, p, l.auto_lock_mins == mins).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update_settings(move |s| s.lock.auto_lock_mins = mins, cx)
                    }),
                ),
            );
        }
        page.child(ui::row(
            "Lock after",
            Some("Without mouse or keyboard in Kopermail for this long"),
            chips,
            p,
        ))
        .child(self.toggle(
            "lock-start",
            "Lock at start",
            Some("Kopermail starts locked"),
            l.lock_on_start,
            |s| s.lock.lock_on_start = !s.lock.lock_on_start,
            p,
            cx,
        ))
        .child(ui::row(
            "Lock now",
            None,
            Button::new("lock-now")
                .label("Lock now")
                .small()
                .outline()
                .on_click(cx.listener(|this, _, _, cx| this.lock_now(cx))),
            p,
        ))
    }

    pub fn has_pin(&self) -> bool {
        self.settings.lock.has_pin()
    }

    /// Lock now (only with a pin). Every window hides its content.
    pub fn lock_now(&mut self, cx: &mut Context<Self>) {
        if !self.has_pin() {
            self.notice = Some("Set a PIN first: Settings, Lock".into());
            cx.notify();
            return;
        }
        self.lock.locked = true;
        self.lock.error = None;
        // locked: no pictures of mails left in memory outside the encrypted cache
        mail::attachments::forget_pictures();
        tracing::info!("locked");
        cx.notify();
        cx.refresh_windows();
    }

    /// Mouse or keyboard in the main window: the idle time starts over.
    pub(crate) fn touch(&mut self) {
        self.lock.last_active = Instant::now();
    }

    /// At start: locked when the setting says so, and the idle check for the auto lock.
    pub fn start_lock(&mut self, cx: &mut Context<Self>) {
        if self.has_pin() && self.settings.lock.lock_on_start {
            self.lock.locked = true;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(IDLE_CHECK).await;
                let alive = this.update(cx, |s, cx| {
                    let mins = s.settings.lock.auto_lock_mins;
                    let idle = s.lock.last_active.elapsed();
                    if s.has_pin()
                        && mins > 0
                        && !s.lock.locked
                        && idle >= Duration::from_secs(u64::from(mins) * 60)
                    {
                        s.lock_now(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Still waiting after wrong tries: says so and gives true.
    pub(crate) fn unlock_waits(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(until) = self.lock.wait_until.filter(|u| Instant::now() < *u) else {
            return false;
        };
        let left = until.duration_since(Instant::now()).as_secs() + 1;
        self.lock.error = Some(format!("Too many tries, wait {left} s"));
        cx.notify();
        true
    }

    /// The pin or the pattern was right: open again.
    pub(crate) fn unlocked(&mut self, cx: &mut Context<Self>) {
        self.lock = LockState {
            input: self.lock.input.take(),
            _sub: self.lock._sub.take(),
            ..LockState::default()
        };
        tracing::info!("unlocked");
        self.warm_renderer_soon();
        self.open_waiting_mailto(cx);
        if let Some(path) = self.eml_waits.take() {
            self.open_eml_path(path, cx);
        }
        cx.refresh_windows();
        cx.notify();
    }

    /// A wrong pin or pattern: counted together, the wait grows.
    pub(crate) fn unlock_failed(&mut self, what: &str, cx: &mut Context<Self>) {
        self.lock.fails += 1;
        self.lock.wait_until = wait_after(self.lock.fails).map(|d| Instant::now() + d);
        tracing::info!("wrong {what} ({} in a row)", self.lock.fails);
        self.lock.error = Some(match wait_after(self.lock.fails) {
            Some(d) => format!("Wrong {what}, wait {} s", d.as_secs()),
            None => format!("Wrong {what}"),
        });
        cx.notify();
    }

    fn try_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.lock.input.clone() else {
            return;
        };
        if self.unlock_waits(cx) {
            return;
        }
        let pin = input.read(cx).value().to_string();
        input.update(cx, |s, cx| s.set_value("", window, cx));
        let ok = self
            .settings
            .lock
            .pin_hash
            .as_deref()
            .is_some_and(|h| vault::pin::check_pin(&pin, h));
        if ok {
            self.unlocked(cx);
        } else {
            self.unlock_failed("PIN", cx);
        }
    }

    /// Top of the lock card: logo, the name of the app and its version. A title of the
    /// user's own (appearance) goes under it, the app name stays the big one.
    fn lock_head(&self, p: &Palette) -> gpui::Div {
        let own_title = self
            .settings
            .appearance
            .title
            .clone()
            .filter(|t| !t.trim().is_empty() && t != settings::DISPLAY_NAME);
        v_flex()
            .items_center()
            .gap_2()
            .child(crate::ui::glowing_logo("lock-logo", LOGO_BIG, p.accent, crate::ui::Glow::SHORT))
            .child(
                div()
                    .pt_1()
                    .text_3xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(p.text)
                    .child(settings::DISPLAY_NAME),
            )
            .child(
                div()
                    .px_2()
                    .py(px(1.))
                    .rounded_full()
                    .border_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.muted)
                    .child(concat!("Version ", env!("CARGO_PKG_VERSION"))),
            )
            .children(own_title.map(|t| div().text_sm().text_color(p.muted).child(t)))
    }

    /// The whole window while locked: the name, a pin field, Unlock.
    pub(crate) fn lock_screen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = crate::theme::palette(cx);
        if self.lock.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("PIN"));
            self.lock._sub =
                Some(
                    cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
                        if matches!(ev, InputEvent::PressEnter { .. }) {
                            this.try_unlock(window, cx);
                        }
                    }),
                );
            self.lock.input = Some(input);
        }
        let Some(input) = self.lock.input.clone() else {
            return div().into_any_element();
        };
        // only when it has not the focus: on every frame (the glow draws 20 a second)
        // it started the blink again and the cursor flashed very fast
        if !gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window) {
            input.update(cx, |s, cx| s.focus(window, cx));
        }
        // one card in both themes: a 1px line and a light shadow. In a dark theme the
        // side colour can be the same as the background, then the hover colour is used
        let card_bg = if p.surface == p.bg {
            p.raised
        } else {
            p.surface
        };
        let shadow = vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., 0.08),
            offset: gpui::point(px(0.), px(2.)),
            blur_radius: px(8.),
            spread_radius: px(0.),
            inset: false,
        }];
        let card = v_flex()
            .items_center()
            .gap_4()
            .px_12()
            .py_10()
            .rounded_xl()
            .border_1()
            .border_color(p.border)
            .bg(card_bg)
            .shadow(shadow)
            .w(px(CARD_W))
            .child(self.lock_head(&p))
            .child(div().w_full().h(px(1.)).bg(p.border))
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(if self.settings.lock.has_pattern() {
                        "Locked. Draw your pattern, or enter your PIN."
                    } else {
                        "Locked. Enter your PIN."
                    }),
            )
            .when(self.settings.lock.has_pattern(), |d| {
                d.child(self.pattern_grid(crate::lock_pattern::Grid::Unlock, &p, cx))
            })
            .child(
                // a pin is 10 digits at most: a short field
                h_flex()
                    .gap_2()
                    .w(px(220.))
                    .child(div().flex_1().child(Input::new(&input)))
                    .child(
                        Button::new("lock-unlock")
                            .label("Unlock")
                            .primary()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.try_unlock(window, cx)),
                            ),
                    ),
            )
            .children(
                self.lock
                    .error
                    .clone()
                    .map(|e| div().text_sm().text_color(p.danger).child(e)),
            );
        let bar = self.lock_bar(&p, window, cx);
        v_flex()
            .id("lock-screen")
            .size_full()
            .bg(p.bg)
            .child(bar)
            .child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(card),
            )
            .into_any_element()
    }

    /// The top bar of the locked window: empty, only the window buttons and the drag.
    /// Without it there was no way to move, minimize or close the window while locked.
    fn lock_bar(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let system_bar =
            crate::chrome::opened_with(window, cx, self.settings.appearance.system_title_bar);
        let is_title_bar = crate::chrome::is_title_bar(window, system_bar);
        if !is_title_bar {
            // the system draws its own bar, nothing to add
            return div().into_any_element();
        }
        let buttons = crate::chrome::draws_buttons(window, system_bar);
        let close_to_tray = self.settings.general.close_to_tray;
        let bar = h_flex()
            .flex_none()
            .w_full()
            .h(crate::theme::spx(crate::views::shell::TOP_BAR_H))
            .justify_end()
            .items_center()
            .pl(crate::chrome::left_inset(window, system_bar))
            .when(buttons, |b| {
                let on_close: crate::chrome::OnClose = std::rc::Rc::new(move |window, _| {
                    crate::close_main_window(close_to_tray, window)
                });
                b.child(crate::chrome::window_buttons(p, window, on_close))
            });
        crate::chrome::title_bar(bar, window, cx, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_after_the_free_tries() {
        assert_eq!(wait_after(0), None);
        assert_eq!(wait_after(FREE_TRIES - 1), None);
        assert_eq!(wait_after(FREE_TRIES), Some(Duration::from_secs(5)));
        assert_eq!(wait_after(FREE_TRIES + 1), Some(Duration::from_secs(10)));
        assert_eq!(wait_after(FREE_TRIES + 2), Some(Duration::from_secs(20)));
        assert_eq!(wait_after(100), Some(MAX_WAIT));
    }
}
