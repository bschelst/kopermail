// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The glue the template editor and the compose window share: the "Insert variable"
//! list, the autocomplete while typing {{, and the keys that go to that list.

use std::rc::Rc;

use gpui::{
    AppContext as _, Context, Entity, IntoElement as _, ParentElement as _, Styled as _,
    Subscription, Window, div, px,
};
use richtext::Pos;

use super::Ctx;
use super::picker::{VarPicked, VarPicker};
use crate::editor::RichEditor;
use crate::theme::Palette;

#[derive(Default)]
pub(crate) struct VarUi {
    /// the list behind the button, with its own search field
    pub pick: Option<(Entity<VarPicker>, Subscription)>,
    /// the list while typing {{, the editor keeps the focus
    pub auto: Option<(Entity<VarPicker>, Subscription)>,
    /// the typed word the autocomplete is for: from, to, the text then
    pub token: Option<(Pos, Pos, String)>,
    /// a variable was just put in: that change must not open the list again
    pub just_picked: bool,
}

/// What a host does with a picked variable: (the variable, the typed word to replace).
pub(crate) type OnPick<V> = fn(&mut V, &str, Option<(Pos, Pos, String)>, &mut Context<V>);

/// Where a host keeps its VarUi.
pub(crate) trait HasVars: Sized + 'static {
    fn vars(&mut self) -> Option<&mut VarUi>;
}

/// The list behind the button.
pub(crate) fn open_pick<V: HasVars>(
    this: &mut V,
    ctx: Rc<Ctx>,
    p: Palette,
    on_pick: OnPick<V>,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let picker = cx.new(|cx| VarPicker::new(ctx, p, window, cx));
    let sub = cx.subscribe(&picker, move |v: &mut V, _, ev: &VarPicked, cx| {
        if let Some(ui) = v.vars() {
            ui.pick = None;
        }
        if let Some(var) = ev.0.clone() {
            if let Some(ui) = v.vars() {
                ui.just_picked = true;
            }
            on_pick(v, &var, None, cx);
        }
        cx.notify();
    });
    if let Some(ui) = this.vars() {
        ui.pick = Some((picker, sub));
        ui.auto = None;
    }
    cx.notify();
}

/// After every change of the text: a {{ word before the cursor opens (or narrows)
/// the autocomplete, anything else closes it.
pub(crate) fn follow_typing<V: HasVars>(
    editor: &Entity<RichEditor>,
    ctx: impl FnOnce(&mut V, &mut Context<V>) -> Rc<Ctx>,
    p: Palette,
    on_pick: OnPick<V>,
    this: &mut V,
    cx: &mut Context<V>,
) {
    if let Some(ui) = this.vars()
        && ui.just_picked
    {
        ui.just_picked = false;
        return;
    }
    let typed = editor.read(cx).typed_var();
    let Some((a, b, word)) = typed else {
        if let Some(ui) = this.vars()
            && (ui.auto.is_some() || ui.token.is_some())
        {
            ui.auto = None;
            ui.token = None;
            cx.notify();
        }
        return;
    };
    let has = this.vars().is_some_and(|ui| ui.auto.is_some());
    if !has {
        let ctx = ctx(this, cx);
        let picker = cx.new(|_| VarPicker::auto(ctx, p));
        let sub = cx.subscribe(&picker, move |v: &mut V, _, ev: &VarPicked, cx| {
            let token = v.vars().and_then(|ui| {
                ui.auto = None;
                ui.just_picked = ev.0.is_some();
                ui.token.take()
            });
            if let Some(var) = ev.0.clone() {
                on_pick(v, &var, token, cx);
            }
            cx.notify();
        });
        if let Some(ui) = this.vars() {
            ui.auto = Some((picker, sub));
        }
    }
    let token = (a, b, word.clone());
    if let Some(ui) = this.vars() {
        ui.token = Some(token);
        if let Some((pk, _)) = &ui.auto {
            let pk = pk.clone();
            pk.update(cx, |pk, cx| pk.set_query(&word, cx));
            if !pk.read(cx).has_hits() {
                ui.auto = None;
            }
        }
    }
    cx.notify();
}

/// The keys while the autocomplete is open: up, down, Enter or Tab to take, Escape.
/// True when the key went to the list.
pub(crate) fn auto_key<V: HasVars>(this: &mut V, key: &str, cx: &mut Context<V>) -> bool {
    let Some(pk) = this.vars().and_then(|ui| ui.auto.as_ref().map(|(p, _)| p.clone())) else {
        return false;
    };
    match key {
        "down" | "up" => pk.update(cx, |pk, cx| pk.step(key == "down", cx)),
        "enter" | "tab" => pk.update(cx, |pk, cx| pk.pick(cx)),
        "escape" => {
            if let Some(ui) = this.vars() {
                ui.auto = None;
                ui.token = None;
            }
            cx.notify();
        }
        _ => return false,
    }
    true
}

/// The open list over the editor, top right.
pub(crate) fn layer(ui: &VarUi) -> Option<gpui::AnyElement> {
    let pk = ui
        .pick
        .as_ref()
        .or(ui.auto.as_ref())
        .map(|(p, _)| p.clone())?;
    // painted last, so the text under the editor does not draw over the list
    // anchored + snap: in a low window it moves up in stead of falling of the bottom
    let list = gpui::anchored()
        .anchor(gpui::Anchor::TopRight)
        .snap_to_window_with_margin(px(8.))
        .child(pk);
    Some(
        gpui::deferred(div().absolute().top(px(8.)).right(px(8.)).child(list))
            .with_priority(1)
            .into_any_element(),
    )
}
