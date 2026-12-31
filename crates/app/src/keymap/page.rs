// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Keyboard shortcuts: the commands in groups with a search, per row the
//! keys as keycaps, Change (press the new keys), Reset, and Reset all. A key that an
//! other command has already gives a warning with the choice to take it over.

use lang::tr;
use std::time::Duration;

use gpui::{
    Context, Div, Entity, FocusHandle, InteractiveElement as _, Keystroke, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::*, px,
};
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;

use super::keys::{self, KeyError};
use super::registry::{COMMANDS, Command, Group, find};
use crate::settings::Section;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// time to press the second key of a chord
const CHORD_WAIT: Duration = Duration::from_millis(900);
/// the list scrolls in itself, the page around it keeps its buttons in view
const LIST_MAX_H: f32 = 440.;

#[derive(Default)]
pub struct PageState {
    pub(crate) search: Option<Entity<InputState>>,
    search_sub: Option<Subscription>,
    /// only this group, None: all
    group: Option<Group>,
    capture: Option<Capture>,
    /// eats every key while a new one is pressed
    intercept: Option<Subscription>,
    focus: Option<FocusHandle>,
    /// a key that an other command has: wait for take over or cancel
    clash: Option<Clash>,
    /// why the last key was not taken
    problem: Option<String>,
}

struct Capture {
    id: &'static str,
    strokes: Vec<Keystroke>,
    /// a newer key press makes the chord timer of the older one stop
    round: u64,
}

struct Clash {
    id: &'static str,
    key: String,
    others: Vec<&'static str>,
}

impl Shell {
    /// make the search field of the page, once
    pub(crate) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcuts_ui.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Search commands or keys")));
            self.shortcuts_ui.search_sub =
                Some(cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify()));
            self.shortcuts_ui.search = Some(input);
        }
    }

    pub(crate) fn start_capture(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.shortcuts_ui.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        // no text field may get the keys while capturing
        window.focus(&focus, cx);
        self.shortcuts_ui.clash = None;
        self.shortcuts_ui.problem = None;
        self.shortcuts_ui.capture = Some(Capture { id, strokes: Vec::new(), round: 0 });
        let me = cx.weak_entity();
        self.shortcuts_ui.intercept = Some(cx.intercept_keystrokes(move |ev, _window, cx| {
            let k = ev.keystroke.clone();
            let _ = me.update(cx, |s, cx| s.capture_key(k, cx));
            cx.stop_propagation();
        }));
        cx.notify();
    }

    fn stop_capture(&mut self, cx: &mut Context<Self>) {
        self.shortcuts_ui.capture = None;
        self.shortcuts_ui.intercept = None;
        cx.notify();
    }

    fn capture_key(&mut self, k: Keystroke, cx: &mut Context<Self>) {
        if matches!(k.key.as_str(), "shift" | "control" | "alt" | "platform" | "function") {
            return;
        }
        let Some(c) = self.shortcuts_ui.capture.as_mut() else {
            return;
        };
        let plain = k.modifiers == gpui::Modifiers::none();
        if c.strokes.is_empty() && plain && k.key == "escape" {
            self.stop_capture(cx);
            return;
        }
        if c.strokes.is_empty() && plain && k.key == "backspace" {
            let id = c.id;
            self.stop_capture(cx);
            self.set_keys(id, Vec::new(), cx);
            return;
        }
        c.strokes.push(Keystroke { key_char: None, ..k });
        c.round += 1;
        if c.strokes.len() >= settings::MAX_CHORD {
            self.finish_capture(cx);
            return;
        }
        let round = c.round;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHORD_WAIT).await;
            let _ = this.update(cx, |s, cx| {
                if s.shortcuts_ui.capture.as_ref().is_some_and(|c| c.round == round) {
                    s.finish_capture(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_capture(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.shortcuts_ui.capture.take() else {
            return;
        };
        self.stop_capture(cx);
        let Some(cmd) = find(c.id) else {
            return;
        };
        let key = match keys::check(cmd, &keys::canonical(&c.strokes)) {
            Ok(k) => k,
            Err(e) => {
                self.shortcuts_ui.problem = Some(e.text().to_owned());
                return;
            }
        };
        let others = keys::conflicts(&self.settings.shortcuts, cmd.id, &key);
        if others.is_empty() {
            self.set_keys(cmd.id, vec![key], cx);
        } else {
            self.shortcuts_ui.clash = Some(Clash {
                id: cmd.id,
                key,
                others: others.iter().map(|o| o.id).collect(),
            });
        }
    }

    fn set_keys(&mut self, id: &str, new: Vec<String>, cx: &mut Context<Self>) {
        let Some(cmd) = find(id) else { return };
        let next = keys::with_keys(&self.settings.shortcuts, cmd, new);
        self.update_settings(|s| s.shortcuts = next, cx);
        cx.notify();
    }

    fn take_over(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.shortcuts_ui.clash.take() else { return };
        let Some(cmd) = find(c.id) else { return };
        let others: Vec<&Command> = c.others.iter().filter_map(|o| find(o)).collect();
        let next = keys::take_over(&self.settings.shortcuts, cmd, &c.key, &others);
        self.update_settings(|s| s.shortcuts = next, cx);
        cx.notify();
    }

    pub(crate) fn page_shortcuts(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let ui_state = &self.shortcuts_ui;
        let q = ui_state
            .search
            .as_ref()
            .map(|s| s.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let any_changed = COMMANDS.iter().any(|c| keys::is_changed(&self.settings.shortcuts, c));
        let mut chips = gpui_kit::component::h_flex().gap_1().flex_wrap().child(
            ui::chip("sc-group-all", tr!("All"), p, ui_state.group.is_none()).on_click(cx.listener(
                |s, _, _, cx| {
                    s.shortcuts_ui.group = None;
                    cx.notify();
                },
            )),
        );
        for (i, g) in Group::ALL.iter().copied().enumerate() {
            chips = chips.child(
                ui::chip(("sc-group", i), g.label(), p, ui_state.group == Some(g)).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.shortcuts_ui.group = Some(g);
                        cx.notify();
                    }),
                ),
            );
        }
        let reset_all = ui::button("sc-reset-all", tr!("Reset all"), false)
            .disabled(!any_changed)
            .when(any_changed, |b| {
                b.on_click(cx.listener(|s, _, _, cx| {
                    s.shortcuts_ui.clash = None;
                    s.update_settings(|st| st.shortcuts.clear(), cx);
                    cx.notify();
                }))
            });
        let top = gpui_kit::component::h_flex()
            .gap_3()
            .items_center()
            .pb_2()
            .children(ui_state.search.as_ref().map(|s| {
                div().w(crate::theme::spx(300.)).child(
                    Input::new(s)
                        .small()
                        .prefix(gpui_kit::assets::IconName::Search)
                        .cleanable(true),
                )
            }))
            .child(div().flex_1())
            .child(reset_all);
        div()
            .flex()
            .flex_col()
            .when_some(ui_state.focus.as_ref(), |d, f| d.track_focus(f))
            .child(ui::heading(tr!("Keyboard shortcuts"), p))
            .child(ui::caption(
                tr!("Click Change and press the new keys. Esc cancels, Backspace removes the key. \
                 Ctrl+K then D makes a key after a key."),
                p,
            ))
            .child(div().pt_4().child(top))
            .child(chips)
            .children(ui_state.problem.as_ref().map(|t| {
                div().pt_3().text_sm().text_color(p.danger).child(t.clone())
            }))
            .children(self.clash_panel(p, cx))
            .child(self.shortcut_list(&q, p, cx))
    }

    fn clash_panel(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let c = self.shortcuts_ui.clash.as_ref()?;
        let names: Vec<&str> = c.others.iter().filter_map(|o| find(o)).map(|o| lang::text(o.label)).collect();
        let me = lang::text(find(c.id)?.label);
        Some(
            div()
                .mt_3()
                .p_3()
                .border_1()
                .border_color(p.warning)
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_color(p.text).child(tr!("{key} is already used by {command}.", key = keys::label(&c.key), command = names.join(", "))))
                .child(
                    gpui_kit::component::h_flex()
                        .gap_2()
                        .child(
                            ui::button("sc-take", tr!("Use it for {me}", me = me), true)
                                .on_click(cx.listener(|s, _, _, cx| s.take_over(cx))),
                        )
                        .child(ui::button("sc-keep", tr!("Cancel"), false).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.shortcuts_ui.clash = None;
                                cx.notify();
                            },
                        ))),
                ),
        )
    }

    fn shortcut_list(&self, q: &str, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col();
        let mut shown = 0;
        for g in Group::ALL {
            if self.shortcuts_ui.group.is_some_and(|x| x != g) {
                continue;
            }
            let rows: Vec<&Command> = COMMANDS
                .iter()
                .filter(|c| c.group == g && !c.fixed && self.matches(c, q))
                .collect();
            if rows.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .pt_4()
                    .pb_1()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(g.label()),
            );
            for c in rows {
                shown += 1;
                list = list.child(self.shortcut_row(c, p, cx));
            }
        }
        if shown == 0 {
            list = list.child(div().py_4().text_color(p.muted).child(tr!("No command found")));
        }
        div()
            .id("sc-list")
            .mt_2()
            .max_h(px(LIST_MAX_H))
            .overflow_y_scrollbar()
            .border_t_1()
            .border_color(p.border)
            .child(list)
    }

    fn matches(&self, c: &Command, q: &str) -> bool {
        q.is_empty()
            || c.label.to_lowercase().contains(q)
            || lang::text(c.label).to_lowercase().contains(q)
            || c.id.contains(q)
            || c.group.label().to_lowercase().contains(q)
            || c.group.english().to_lowercase().contains(q)
            || keys::keys_of(&self.settings.shortcuts, c)
                .iter()
                .any(|k| keys::label(k).to_lowercase().contains(q) || keys::plain_label(k).contains(q))
    }

    fn shortcut_row(&self, c: &'static Command, p: &Palette, cx: &mut Context<Self>) -> Div {
        let capturing = self.shortcuts_ui.capture.as_ref().filter(|x| x.id == c.id);
        let changed = keys::is_changed(&self.settings.shortcuts, c);
        let keys_now = keys::keys_of(&self.settings.shortcuts, c);
        let mut caps = gpui_kit::component::h_flex().gap_2().flex_wrap();
        if let Some(cap) = capturing {
            let typed = keys::canonical(&cap.strokes);
            caps = caps.child(
                div()
                    .px_2()
                    .py_0p5()
                    .border_1()
                    .border_color(p.accent)
                    .text_sm()
                    .text_color(p.accent)
                    .child(if typed.is_empty() {
                        tr!("Press the new keys...").to_owned()
                    } else {
                        format!("{} ...", keys::label(&typed))
                    }),
            );
        } else if keys_now.is_empty() {
            caps = caps.child(div().text_sm().text_color(p.muted).child(tr!("No key")));
        } else {
            for k in &keys_now {
                caps = caps.child(keycaps(k, p));
            }
        }
        let id = c.id;
        let change = if capturing.is_some() {
            ui::button(("sc-cancel", idx(id)), tr!("Cancel"), false)
                .on_click(cx.listener(|s, _, _, cx| s.stop_capture(cx)))
        } else {
            ui::button(("sc-change", idx(id)), tr!("Change"), false).on_click(cx.listener(
                move |s, _, window, cx| s.start_capture(id, window, cx),
            ))
        };
        // no reset on a row with its defaults, the place stays so the buttons line up
        let reset = if changed {
            ui::button(("sc-reset", idx(id)), tr!("Reset"), false)
                .on_click(cx.listener(move |s, _, _, cx| {
                    let defaults = find(id)
                        .map(|c| keys::keys_of(&Default::default(), c))
                        .unwrap_or_default();
                    s.set_keys(id, defaults, cx);
                }))
                .text_sm()
                .into_any_element()
        } else {
            div().into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .py_2()
            .pr_3()
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(p.text).child(lang::text(c.label)))
                    .when(changed, |d| d.child(div().text_xs().text_color(p.accent).child(tr!("changed")))),
            )
            .child(div().w(crate::theme::spx(230.)).child(caps))
            // a fixed place for the buttons, a Reset that comes may not move Change.
            // Change sits at the right edge like the other settings rows
            .child(
                gpui_kit::component::h_flex()
                    .w(crate::theme::spx(150.))
                    .gap_2()
                    .justify_end()
                    .child(reset)
                    .child(change.text_sm()),
            )
    }
}

/// a number for the element ids of a row
fn idx(id: &str) -> usize {
    COMMANDS.iter().position(|c| c.id == id).unwrap_or(usize::MAX)
}

/// one key as caps: [Ctrl] [Shift] [R]
pub(super) fn keycaps(key: &str, p: &Palette) -> Div {
    let mut row = gpui_kit::component::h_flex().gap_0p5().items_center();
    for cap in keys::caps(key) {
        if cap == tr!("then") {
            row = row.child(div().px_1().text_xs().text_color(p.muted).child(tr!("then")));
            continue;
        }
        row = row.child(
            div()
                .min_w(px(22.))
                .px_1p5()
                .py_0p5()
                .border_1()
                .border_b_2()
                .border_color(p.border)
                .bg(p.surface)
                .text_xs()
                .text_color(p.text)
                .flex()
                .justify_center()
                .child(cap),
        );
    }
    row
}

/// --demo-open=shortcuts, shortcuts-capture, shortcuts-clash, shortcuts-changed and
/// shortcuts-help
pub(crate) fn demo(s: &mut Shell, open: &str, window: &mut Window, cx: &mut Context<Shell>) {
    if open == "shortcuts-help" {
        s.open_section(Section::Help, window, cx);
        return;
    }
    s.open_section(Section::Shortcuts, window, cx);
    match open {
        "shortcuts-capture" => s.start_capture("mail.reply", window, cx),
        "shortcuts-clash" => {
            s.shortcuts_ui.clash = Some(Clash {
                id: "mail.archive",
                key: "ctrl-r".into(),
                others: vec!["mail.reply"],
            });
        }
        "shortcuts-changed" => {
            let mut m = settings::Shortcuts::new();
            m.insert("mail.archive".into(), vec!["ctrl-shift-a".into()]);
            m.insert("mail.toggle_flag".into(), vec![]);
            s.update_settings(|st| st.shortcuts = m, cx);
        }
        "shortcuts-problem" => {
            s.shortcuts_ui.problem = Some(KeyError::TypingKey.text().to_owned());
        }
        _ => {}
    }
    cx.notify();
}
