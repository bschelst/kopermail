// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The popups that sit over the whole app (confirm, welcome, new search folder): the one
//! on top takes the focus, Esc cancels, Enter takes the default button (Cancel when the
//! yes button is red), and the mail shortcuts like Delete or Backspace dont reach the list behind it.

use gpui::{
    App, Context, Div, FocusHandle, InteractiveElement as _, KeyDownEvent, Modifiers, Stateful,
    Window,
};

use crate::state::Shell;

/// key context of a popup, deeper than the "Mail" one of the shell
pub(crate) const CONTEXT: &str = "Modal";

// the keys of the mail list are muted in a popup by keymap::bindings, a text field
// in the popup still gets them (its context is deeper)

/// Which popup is on top. Only that one gets the focus and the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Modal {
    Onboarding,
    SearchFolder,
    Confirm,
    /// the export / copy popup of a .pst
    Pst,
}

impl Modal {
    /// The one drawn last wins, same order as the layers in the shell.
    pub(crate) fn top(onboarding: bool, search_folder: bool, confirm: bool) -> Option<Self> {
        if confirm {
            Some(Self::Confirm)
        } else if search_folder {
            Some(Self::SearchFolder)
        } else if onboarding {
            Some(Self::Onboarding)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Cancel,
    Default,
}

/// What a key does in a popup. `enter_ok` false: Enter does nothing (a red button, or
/// a popup without a default like the welcome one).
pub(crate) fn answer_for(key: &str, mods: &Modifiers, enter_ok: bool) -> Option<Answer> {
    if mods.modified() {
        return None;
    }
    match key {
        "escape" => Some(Answer::Cancel),
        "enter" if enter_ok => Some(Answer::Default),
        _ => None,
    }
}

pub struct ModalFocus {
    pub(crate) handle: FocusHandle,
    /// the popup that had the focus in the last frame
    top: Option<Modal>,
    /// the settings page of the last frame
    page: Option<crate::settings::Section>,
    /// the card of the settings popup, Tab stays in it
    pub(crate) settings: FocusHandle,
    /// the card of the big template preview over the settings, the same
    pub(crate) preview: FocusHandle,
    /// that preview was open in the last frame
    had_preview: bool,
    /// something was over the settings in the last frame
    had_layer: bool,
    /// the field that had the focus before the settings opened (a mail being written)
    before_settings: Option<FocusHandle>,
    /// the welcome popup in a window that is too small for it
    pub(crate) welcome_scroll: gpui::ScrollHandle,
}

impl ModalFocus {
    pub fn new(cx: &mut App) -> Self {
        Self {
            handle: cx.focus_handle(),
            top: None,
            page: None,
            settings: cx.focus_handle(),
            preview: cx.focus_handle(),
            had_preview: false,
            had_layer: false,
            before_settings: None,
            welcome_scroll: gpui::ScrollHandle::new(),
        }
    }
}

impl Shell {
    pub(crate) fn top_modal(&self) -> Option<Modal> {
        if self.lock.locked {
            return None;
        }
        // the .pst popup sits under a question only
        if self.pst.dialog.is_some() && self.dialog.is_none() {
            return Some(Modal::Pst);
        }
        Modal::top(
            self.onboarding,
            self.search_folders.dialog.is_some(),
            self.dialog.is_some(),
        )
    }

    /// Every frame: a popup that just came on top gets the focus, when the last one
    /// goes the focus is back on the app (else the shortcuts are dead).
    pub(crate) fn sync_modal_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let top = self.top_modal();
        if top == self.modal.top {
            // a mail link at the start opens a mail under the welcome popup and that one
            // took the focus: Esc did nothing then
            if top == Some(Modal::Onboarding) && !self.modal.handle.contains_focused(window, cx) {
                window.focus(&self.modal.handle, cx);
            }
            return;
        }
        self.modal.top = top;
        let focused = window.focused(cx);
        match top {
            Some(m) => {
                // a name to type: the opener put the focus in that field already
                let own_field = match m {
                    Modal::Confirm => self.dialog.as_ref().is_some_and(|d| d.has_input()),
                    Modal::SearchFolder => true,
                    Modal::Onboarding | Modal::Pst => false,
                };
                let in_field = focused.as_ref().is_some_and(|h| {
                    ![&self.focus, &self.modal.handle, &self.modal.settings].contains(&h)
                });
                if !(own_field && in_field) {
                    window.focus(&self.modal.handle, cx);
                }
            }
            None => {
                // only when nothing else took it, like a field the popup opened
                if focused.is_none_or(|h| h == self.modal.handle) {
                    window.focus(&self.focus, cx);
                }
            }
        }
    }

    fn preview_open(&self) -> bool {
        self.snippet_edit.as_ref().is_some_and(|e| e.big.is_some())
    }

    /// A card or panel is drawn over the settings popup: Tab is for its buttons then, not
    /// for the popup under it
    pub(crate) fn layer_over_settings(&self) -> bool {
        self.preview_open()
            || self.meeting_panel.is_some()
            || self.outbox_panel
            || self.local.panel
            || self.bell_panel
            || self.mbox_job.is_some()
            || self.mail_import.is_some()
            || self.jump.open.is_some()
    }

    /// Every frame: a button or field of a settings page keeps the focus after that page
    /// is gone, and then no key works anymore. The popup gets it back then, or the app when
    /// it is closed. While it is open Tab may not go to what is behind it, so the focus is
    /// always in there. A mail being written behind it has it again after.
    pub(crate) fn sync_settings_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = match self.view {
            crate::state::View::Settings(s) => Some(s),
            _ => None,
        };
        let before = std::mem::replace(&mut self.modal.page, page);
        let preview = page.is_some() && self.preview_open();
        let opened = !std::mem::replace(&mut self.modal.had_preview, preview) && preview;
        let layer = page.is_some() && self.layer_over_settings();
        let uncovered = std::mem::replace(&mut self.modal.had_layer, layer) && !layer;
        if page.is_some() && self.top_modal().is_none() {
            let focused = window.focused(cx);
            // just opened, or something gave it to the app: nobody has it in the popup
            let lost = focused.as_ref().is_none_or(|h| *h == self.focus) && !self.layer_over_settings();
            // what was on top is gone: its button may have the focus still, or Tab went to
            // the app behind the popup
            let left = uncovered && !self.modal.settings.contains_focused(window, cx);
            if opened {
                window.focus(&self.modal.preview, cx);
            } else if before.is_none() || lost || left {
                if before.is_none() {
                    self.modal.before_settings = focused.filter(|h| *h != self.focus);
                }
                window.focus(&self.modal.settings, cx);
            }
        }
        if before.is_none() || before == page {
            return;
        }
        // after this frame is drawn, only then it is known what is still on screen
        cx.defer_in(window, |this, window, cx| {
            // a button that is gone took its focus along, then there is none at all
            let gone = !this.focus.contains_focused(window, cx);
            if !gone || this.top_modal().is_some() {
                return;
            }
            let back = match this.view {
                crate::state::View::Settings(_) => Some(this.modal.settings.clone()),
                // only when that field is still on screen
                _ => this.modal.before_settings.take().filter(|h| this.focus.contains(h, window)),
            };
            window.focus(back.as_ref().unwrap_or(&this.focus), cx);
        });
    }

    /// Esc and Enter for a popup layer, and its own key context. `which` is the popup
    /// the layer shows, only the one on top tracks the focus.
    pub(crate) fn modal_keys(
        &self,
        layer: Stateful<Div>,
        which: Modal,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.top_modal() != Some(which) {
            return layer;
        }
        layer
            .key_context(CONTEXT)
            .track_focus(&self.modal.handle)
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let enter_ok = this.modal_enter_ok(which);
                let Some(a) = answer_for(&ev.keystroke.key, &ev.keystroke.modifiers, enter_ok)
                else {
                    return;
                };
                // Esc would close the settings behind it too
                cx.stop_propagation();
                this.modal_answer(which, a, window, cx);
            }))
    }

    fn modal_enter_ok(&self, which: Modal) -> bool {
        match which {
            // a red one too: there Cancel is the default (see modal_answer)
            Modal::Confirm => self.dialog.is_some(),
            Modal::SearchFolder => true,
            Modal::Onboarding | Modal::Pst => false,
        }
    }

    fn modal_answer(&mut self, which: Modal, a: Answer, _: &mut Window, cx: &mut Context<Self>) {
        let yes = a == Answer::Default;
        match which {
            Modal::Confirm => {
                // like outlook: on a red (can not undo) question Enter is Cancel, the footer
                // says so. Enter did nothing there before, that looked broken
                let danger = self.dialog.as_ref().is_some_and(|d| d.danger);
                self.answer(yes && !danger, cx)
            }
            Modal::SearchFolder => self.answer_search_folder(yes, cx),
            Modal::Pst => {
                if !yes {
                    self.pst_dialog_cancel(cx);
                }
            }
            Modal::Onboarding => {
                if !yes {
                    self.onboarding = false;
                    cx.notify();
                }
            }
        }
    }

    /// Esc on the app itself (no popup): close the settings, else the newest invite popup.
    pub(crate) fn escape_pressed(&mut self, cx: &mut Context<Self>) {
        // the bell popup is on top of all, it goes first
        if self.bell_panel {
            self.close_bell_panel(cx);
            return;
        }
        if matches!(self.view, crate::state::View::Settings(_)) {
            if self.close_template_preview(cx) {
                return;
            }
            if self.imap_form.take().is_some() {
                cx.notify();
                return;
            }
            self.close_settings(cx);
            return;
        }
        // a event being dragged goes back first
        if self.cal_drag_cancel(cx) {
            return;
        }
        // the list of a "+N" block in the calendar
        if self.cal.more.take().is_some() {
            cx.notify();
            return;
        }
        if let Some(key) = self.invite_popup.cards.first().map(|c| c.key) {
            self.invite_popup.take(key);
            cx.notify();
            return;
        }
        // the open event card in the calendar, or the next meeting from above the ribbon
        if self.meeting_panel.take().is_some() {
            cx.notify();
            return;
        }
        if self.view == crate::state::View::Calendar && self.cal.form.is_none() && self.cal.open.take().is_some() {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_drawn_popup_is_on_top() {
        assert_eq!(Modal::top(false, false, false), None);
        assert_eq!(Modal::top(true, false, false), Some(Modal::Onboarding));
        assert_eq!(Modal::top(true, true, false), Some(Modal::SearchFolder));
        assert_eq!(Modal::top(true, true, true), Some(Modal::Confirm));
    }

    #[test]
    fn esc_cancels_enter_only_when_allowed() {
        let none = Modifiers::default();
        assert_eq!(answer_for("escape", &none, false), Some(Answer::Cancel));
        assert_eq!(answer_for("enter", &none, true), Some(Answer::Default));
        // a red button has no default
        assert_eq!(answer_for("enter", &none, false), None);
        assert_eq!(answer_for("a", &none, true), None);
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        assert_eq!(answer_for("enter", &ctrl, true), None);
    }

    #[test]
    fn every_mail_key_is_blocked() {
        // the keys of the mail list are muted in a popup
        for k in [
            "delete",
            "shift-delete",
            "backspace",
            "insert",
            "up",
            "down",
        ] {
            let muted = crate::keymap::registry::COMMANDS
                .iter()
                .filter(|c| c.masked_in_popup)
                .any(|c| c.defaults.contains(&k));
            assert!(muted, "{k}");
        }
    }

    #[test]
    fn problem_notices_go_red() {
        use crate::views::shell::is_problem;
        assert!(is_problem("Stopped, see the log"));
        assert!(is_problem("3 of 9 not moved: http 500"));
        assert!(is_problem(
            "The archive API refused the request (http 403)."
        ));
        assert!(!is_problem("Demo mode: folders are not changed"));
        assert!(!is_problem("Folder moved"));
    }
}
