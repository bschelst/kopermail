// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The rules for keys, without a window: parse and check a key for a command, the keys
//! a command has now, and who else has a key already. The page and the binding both
//! go through here, so the tests cover what the app does.

use lang::{tr, trc};
use gpui::Keystroke;
use settings::Shortcuts;

use super::registry::{COMMANDS, Command, EDITOR, MAIL, find};

/// why a key can not go on a command
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// gpui can not read it
    Unreadable,
    /// more then two strokes
    TooLong,
    /// a letter or digit alone would take the typing away from the text fields
    TypingKey,
    /// delete for good and friends need ctrl, alt, shift or the os key
    NeedsModifier,
    /// a modifier alone is no shortcut
    ModifierOnly,
    /// macos keeps it for itself (quit, hide, app switch, screenshots...)
    Reserved,
}

impl KeyError {
    pub fn text(&self) -> &'static str {
        match self {
            KeyError::Unreadable => tr!("That key is not known"),
            KeyError::TooLong => tr!("At most two keys after each other"),
            KeyError::TypingKey => {
                tr!("A letter, digit or space needs Ctrl or Alt, else typing in the text fields breaks")
            }
            KeyError::NeedsModifier => tr!("This command can not be undone, it needs Ctrl, Alt or Shift"),
            KeyError::ModifierOnly => tr!("Press a key with the modifier"),
            KeyError::Reserved => tr!("macOS uses this key itself"),
        }
    }
}

/// Keys of macos and of the app menu (app_menu.rs): never on a command there.
const MAC_RESERVED: &[&str] = &[
    "cmd-q",
    "cmd-h",
    "cmd-alt-h",
    "cmd-m",
    "cmd-,",
    "cmd-tab",
    "cmd-shift-tab",
    "cmd-space",
    "cmd-`",
    "cmd-shift-3",
    "cmd-shift-4",
    "cmd-shift-5",
    "ctrl-cmd-q",
    "ctrl-cmd-f",
    "ctrl-cmd-space",
    // force quit and the next input source
    "cmd-alt-escape",
    "ctrl-space",
];

/// The first stroke is a key macos keeps. Also for the tests on linux, the check
/// itself only runs on a mac.
pub fn is_mac_reserved(strokes: &[Keystroke]) -> bool {
    let Some(first) = strokes.first() else {
        return false;
    };
    let first = canonical(std::slice::from_ref(first));
    MAC_RESERVED.iter().any(|r| {
        parse(r)
            .map(|s| canonical(&s) == first)
            .unwrap_or(false)
    })
}

/// a text field can have the focus in these contexts, so plain letters are off limits
pub fn is_text_context(ctx: &str) -> bool {
    ctx == MAIL || ctx == EDITOR
}

/// keys that type something: one char or space
pub fn is_printable(key: &str) -> bool {
    key == "space" || key.chars().count() == 1
}

fn is_modifier_key(key: &str) -> bool {
    matches!(key, "shift" | "control" | "alt" | "platform" | "function")
}

/// ctrl, alt, the os key or fn: shift alone still types (a capital)
fn has_command_modifier(k: &Keystroke) -> bool {
    k.modifiers.control || k.modifiers.alt || k.modifiers.platform || k.modifiers.function
}

fn has_any_modifier(k: &Keystroke) -> bool {
    has_command_modifier(k) || k.modifiers.shift
}

pub fn parse(key: &str) -> Result<Vec<Keystroke>, KeyError> {
    let strokes = key
        .split_whitespace()
        .map(|s| Keystroke::parse(s).map_err(|_| KeyError::Unreadable))
        .collect::<Result<Vec<_>, _>>()?;
    if strokes.is_empty() {
        return Err(KeyError::Unreadable);
    }
    if strokes.len() > settings::MAX_CHORD {
        return Err(KeyError::TooLong);
    }
    Ok(strokes)
}

/// one way of writing a key, so "secondary-c" and "ctrl-c" are the same on linux
pub fn canonical(strokes: &[Keystroke]) -> String {
    strokes
        .iter()
        .map(Keystroke::unparse)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Can this key go on that command? Gives the key in the canonical way.
pub fn check(cmd: &Command, key: &str) -> Result<String, KeyError> {
    let strokes = parse(key)?;
    let first = strokes.first().ok_or(KeyError::Unreadable)?;
    if strokes.iter().any(|s| is_modifier_key(&s.key)) {
        return Err(KeyError::ModifierOnly);
    }
    if is_text_context(cmd.context) && is_printable(&first.key) && !has_command_modifier(first) {
        return Err(KeyError::TypingKey);
    }
    if cmd.destructive && !has_any_modifier(first) {
        return Err(KeyError::NeedsModifier);
    }
    if cfg!(target_os = "macos") && is_mac_reserved(&strokes) {
        return Err(KeyError::Reserved);
    }
    Ok(canonical(&strokes))
}

/// The keys a command has now: its own from the settings (the good ones), else the
/// defaults. A fixed command always has its defaults.
pub fn keys_of(overrides: &Shortcuts, cmd: &Command) -> Vec<String> {
    match overrides.get(cmd.id).filter(|_| !cmd.fixed) {
        Some(own) => {
            let mut out: Vec<String> = Vec::new();
            for k in own.iter().filter_map(|k| check(cmd, k).ok()) {
                if !out.contains(&k) {
                    out.push(k);
                }
            }
            out
        }
        None => cmd
            .default_keys()
            .iter()
            .filter_map(|k| parse(k).ok())
            .map(|s| canonical(&s))
            .collect(),
    }
}

pub fn is_changed(overrides: &Shortcuts, cmd: &Command) -> bool {
    !cmd.fixed && keys_of(overrides, cmd) != keys_of(&Shortcuts::new(), cmd)
}

/// the same key, or one is the start of a chord of the other: both clash in gpui
fn clash(a: &str, b: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    let n = a.len().min(b.len());
    a[..n] == b[..n]
}

/// The other commands in the same context that have this key already.
pub fn conflicts(overrides: &Shortcuts, id: &str, key: &str) -> Vec<&'static Command> {
    let Some(me) = find(id) else {
        return Vec::new();
    };
    COMMANDS
        .iter()
        .filter(|c| c.id != id && c.context == me.context)
        .filter(|c| keys_of(overrides, c).iter().any(|k| clash(k, key)))
        .collect()
}

/// What the file had wrong, for the log. Unknown ids and fixed commands are dropped,
/// bad keys too.
pub fn validated(overrides: &Shortcuts) -> (Shortcuts, Vec<String>) {
    let mut problems = Vec::new();
    let mut out = Shortcuts::new();
    for (id, keys) in overrides {
        let Some(cmd) = find(id).filter(|c| !c.fixed) else {
            problems.push(tr!("unknown or fixed command {id}", id = id));
            continue;
        };
        let mut good = Vec::new();
        for k in keys {
            match check(cmd, k) {
                Ok(k) if !good.contains(&k) => good.push(k),
                Ok(_) => {}
                Err(e) => problems.push(format!("{id}: {k}: {}", e.text())),
            }
        }
        out.insert(id.clone(), good);
    }
    (out, problems)
}

/// Set the keys of a command, back to no entry when they are the defaults.
pub fn with_keys(overrides: &Shortcuts, cmd: &Command, keys: Vec<String>) -> Shortcuts {
    let mut out = overrides.clone();
    let defaults = keys_of(&Shortcuts::new(), cmd);
    if keys == defaults {
        out.remove(cmd.id);
    } else {
        out.insert(cmd.id.to_owned(), keys);
    }
    out
}

/// Give `key` to `cmd` (in place of its keys), the commands in `take_from` lose it.
pub fn take_over(overrides: &Shortcuts, cmd: &Command, key: &str, take_from: &[&Command]) -> Shortcuts {
    let mut out = overrides.clone();
    for other in take_from {
        let left: Vec<String> = keys_of(&out, other)
            .into_iter()
            .filter(|k| !clash(k, key))
            .collect();
        out = with_keys(&out, other, left);
    }
    // like a normal change: the new key in place of the old ones
    with_keys(&out, cmd, vec![key.to_owned()])
}

/// "ctrl-shift-r" as keycaps: ["Ctrl", "Shift", "R"], a chord gets a "then" between.
pub fn caps(key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, stroke) in key.split_whitespace().enumerate() {
        if i > 0 {
            out.push(tr!("then").to_owned());
        }
        let Ok(k) = Keystroke::parse(stroke) else {
            out.push(stroke.to_owned());
            continue;
        };
        let m = k.modifiers;
        if m.control {
            out.push(trc!("key|Ctrl").into());
        }
        if m.alt {
            out.push("Alt".into());
        }
        if m.platform {
            out.push(if cfg!(target_os = "macos") { "Cmd" } else { "Super" }.into());
        }
        if m.function {
            out.push("Fn".into());
        }
        if m.shift {
            out.push(trc!("key|Shift").into());
        }
        out.push(key_name(&k.key));
    }
    out
}

/// the readable text, "Ctrl+Shift+R", for tooltips
pub fn label(key: &str) -> String {
    caps(key).join("+").replace(&format!("+{}+", tr!("then")), &format!(" {} ", tr!("then")))
}

/// the english text in small letters, "ctrl+shift+r", so a search finds that in every langauge
pub fn plain_label(key: &str) -> String {
    // a - at the end is the minus key itself
    let plus = |s: &str| match s.strip_suffix('-') {
        Some(rest) => rest.replace('-', "+") + "-",
        None => s.replace('-', "+"),
    };
    let strokes: Vec<String> = key.split_whitespace().map(plus).collect();
    let main = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    strokes
        .join(" then ")
        .to_lowercase()
        .replace("secondary", main)
        .replace("pageup", "pgup")
        .replace("pagedown", "pgdn")
}

fn key_name(key: &str) -> String {
    let named = match key {
        "delete" => trc!("key|Del"),
        "backspace" => trc!("key|Backspace"),
        "insert" => trc!("key|Ins"),
        "enter" => trc!("key|Enter"),
        "escape" => trc!("key|Esc"),
        "tab" => trc!("key|Tab"),
        "space" => trc!("key|Space"),
        "left" => trc!("key|Left"),
        "right" => trc!("key|Right"),
        "up" => trc!("key|Up"),
        "down" => trc!("key|Down"),
        "home" => trc!("key|Home"),
        "end" => trc!("key|End"),
        "pageup" => trc!("key|PgUp"),
        "pagedown" => trc!("key|PgDn"),
        _ => "",
    };
    if !named.is_empty() {
        return named.to_owned();
    }
    if let Some(n) = key.strip_prefix('f').filter(|n| n.parse::<u8>().is_ok()) {
        return format!("F{n}");
    }
    key.to_uppercase()
}

/// the text of the keys of a command now, for a tooltip: "Ctrl+R"
pub fn hint(overrides: &Shortcuts, id: &str) -> Option<String> {
    let cmd = find(id)?;
    keys_of(overrides, cmd).first().map(|k| label(k))
}
