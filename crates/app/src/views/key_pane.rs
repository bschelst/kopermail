// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which pane of the mail window has the keys: the list, the open mail or the AI panel.
//! That pane gets a thin edge in the colour of the theme, like the text of a new mail
//! has when you type in it, and the selected mail row is only in that colour while the
//! list has them, like outlook.

use gpui::{
    App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Styled, Window, div,
};

use crate::state::Shell;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum KeyPane {
    /// a text field or a popup has them (search, a dialog)
    #[default]
    Other,
    List,
    Reader,
    Ai,
}

/// The pane the keys go to, by the same rule the key handler of the shell uses: free
/// when nothing or the shell itself has the focus, then `keys_on_list` picks list or mail
pub(crate) fn key_pane(
    ai_has_focus: bool,
    shell_free: bool,
    keys_on_list: bool,
    mail_open: bool,
) -> KeyPane {
    if ai_has_focus {
        return KeyPane::Ai;
    }
    if !shell_free {
        return KeyPane::Other;
    }
    if keys_on_list || !mail_open {
        KeyPane::List
    } else {
        KeyPane::Reader
    }
}

/// The edge over a pane that has the keys. Laid over it and not its own border, so
/// nothing in the pane moves a pixel when the focus goes to a other one. It takes no
/// clicks or scrolling, those go to the pane under it
pub(crate) fn focus_edge(on: bool, p: &Palette) -> Option<Div> {
    on.then(|| div().absolute().inset_0().border_1().border_color(p.accent))
}

/// The selected row is in the theme colour only while the list has the keys, else a
/// soft grey: you see the arrows do not move the list now
pub(crate) fn list_palette(list_has_keys: bool, p: &Palette) -> Palette {
    if list_has_keys {
        return *p;
    }
    Palette { selected: p.text.opacity(0.08), ..*p }
}

impl Shell {
    /// Once per frame, before the panes are drawn
    pub(crate) fn note_key_pane(&mut self, window: &Window, cx: &App) {
        let ai = self.ai_focus.contains_focused(window, cx);
        let free = window.focused(cx).is_none() || self.focus.is_focused(window);
        self.key_pane = key_pane(ai, free, self.keys_on_list, self.body.is_some());
    }

    /// Does this pane get the edge now: only with the setting on (Settings > Appearance)
    pub(crate) fn edge_on(&self, which: KeyPane) -> bool {
        self.settings.appearance.focus_edge && self.key_pane == which
    }

    /// `pane` with the focus edge when it has the keys. A click in it while the AI
    /// panel had them gives the keys back to list and mail
    pub(crate) fn with_focus_edge(
        &self,
        pane: impl IntoElement,
        which: KeyPane,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .relative()
            .size_full()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                    if this.ai_focus.contains_focused(window, cx) {
                        window.focus(&this.focus, cx);
                    }
                }),
            )
            .child(pane)
            .children(focus_edge(self.edge_on(which), p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_go_where_the_handler_sends_them() {
        // the AI panel wins, also when the list had the last click
        assert_eq!(key_pane(true, false, true, true), KeyPane::Ai);
        // a text field has them: no pane lit
        assert_eq!(key_pane(false, false, true, true), KeyPane::Other);
        assert_eq!(key_pane(false, true, true, true), KeyPane::List);
        assert_eq!(key_pane(false, true, false, true), KeyPane::Reader);
        // no mail open: the keys are on the list
        assert_eq!(key_pane(false, true, false, false), KeyPane::List);
    }
}
