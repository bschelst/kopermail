// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Own keyboard shortcuts. The commands with their default keys are in `registry`,
//! the rules in `keys`, the settings page in `page`. Here the keys go into gpui: at the
//! start and after every change all bindings are cleared and made again.

mod help;
pub mod keys;
mod page;
pub mod registry;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui::{App, DummyKeyboardMapper, Global, KeyBinding, KeyBindingContextPredicate, NoAction};
use settings::Shortcuts;

pub(crate) use page::{PageState, demo};

/// the context of a popup, see modal.rs
const POPUP: &str = crate::modal::CONTEXT;

/// The bindings the ui kit made in its init (text fields, menus, dialogs). Kept so a
/// clear does not take them away.
struct KitBindings(Vec<KeyBinding>);

impl Global for KitBindings {}

/// After gpui_kit::init: remember its keys and bind ours.
pub fn init(overrides: &Shortcuts, cx: &mut App) {
    let kit: Vec<KeyBinding> = cx.key_bindings().borrow().bindings().cloned().collect();
    cx.set_global(KitBindings(kit));
    apply(overrides, cx);
}

/// Bind everything again with these own keys.
pub fn apply(overrides: &Shortcuts, cx: &mut App) {
    let (clean, problems) = keys::validated(overrides);
    for p in &problems {
        tracing::warn!("keyboard shortcut skipped: {p}");
    }
    let kit = cx
        .try_global::<KitBindings>()
        .map(|k| k.0.clone())
        .unwrap_or_default();
    let ours = bindings(&clean);
    cx.clear_key_bindings();
    cx.bind_keys(kit);
    cx.bind_keys(ours);
    // the keys of the mac menu bar, else a changed shortcut took Cmd-Q away
    cx.bind_keys(crate::app_menu::menu_keys());
}

fn predicate(ctx: &str) -> Option<Rc<KeyBindingContextPredicate>> {
    match KeyBindingContextPredicate::parse(ctx) {
        Ok(p) => Some(Rc::new(p)),
        Err(e) => {
            tracing::warn!("bad key context {ctx}: {e}");
            None
        }
    }
}

fn binding(key: &str, action: Box<dyn gpui::Action>, ctx: &str) -> Option<KeyBinding> {
    // a binding without its context would fire everywhere, then better none
    let pred = predicate(ctx)?;
    KeyBinding::load(key, action, Some(pred), false, None, &DummyKeyboardMapper)
        .map_err(|e| tracing::warn!("key {key} not bound: {e}"))
        .ok()
}

/// All bindings of the app for these (already checked) own keys.
fn bindings(overrides: &Shortcuts) -> Vec<KeyBinding> {
    let mut out = Vec::new();
    for cmd in registry::COMMANDS {
        for key in keys::keys_of(overrides, cmd) {
            out.extend(binding(&key, (cmd.make)(), cmd.context));
        }
    }
    // a popup on top: the keys of the mail list do nothing there, a text field in the
    // popup still gets them (its context is deeper)
    for cmd in registry::COMMANDS.iter().filter(|c| c.masked_in_popup) {
        for key in keys::keys_of(overrides, cmd) {
            out.extend(binding(&key, Box::new(NoAction), POPUP));
        }
    }
    out
}

/// for tooltips: "Ctrl+Q" or nothing when the command has no key
pub fn hint(overrides: &Shortcuts, id: &str) -> Option<String> {
    keys::hint(overrides, id)
}

/// the label with its key behind it, "Print (Ctrl+P)"
pub fn with_hint(label: &str, overrides: &Shortcuts, id: &str) -> String {
    match hint(overrides, id) {
        Some(k) => format!("{label} ({k})"),
        None => label.to_owned(),
    }
}
