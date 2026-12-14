// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The new mail notification with buttons, straight over the session bus. The
//! click comes back as a signal, and every program on the bus can send such a
//! signal. So only the one from the daemon who showed the notification counts.

use std::collections::HashMap;

use zbus::blocking::{Connection, MessageIterator, fdo::DBusProxy};
use zbus::message::Type;
use zbus::names::OwnedUniqueName;
use zbus::zvariant::Value;
use zbus::MatchRule;

const DAEMON: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// What to show. Text is already escaped for the daemon.
pub(crate) struct NoteText<'a> {
    pub app: &'a str,
    pub summary: &'a str,
    pub body: &'a str,
    pub replace: Option<u32>,
    pub sound: Option<&'a str>,
}

/// A shown notification, the click is not in yet.
pub(crate) struct ButtonNote {
    pub id: u32,
    daemon: OwnedUniqueName,
    signals: MessageIterator,
}

pub(crate) fn show(text: &NoteText<'_>, buttons: &[(&str, &str)]) -> zbus::Result<ButtonNote> {
    let bus = Connection::session()?;
    // listen before the notification is there, a fast click may not get lost
    for member in ["ActionInvoked", "NotificationClosed"] {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(DAEMON)?
            .member(member)?
            .build();
        DBusProxy::new(&bus)?.add_match_rule(rule)?;
    }
    let signals = MessageIterator::from(&bus);
    let actions: Vec<&str> = buttons.iter().flat_map(|(k, l)| [*k, *l]).collect();
    let mut hints: HashMap<&str, Value> = HashMap::new();
    if let Some(sound) = text.sound {
        hints.insert("sound-name", Value::from(sound));
    }
    // the desktop groups it under kopermail and shows that logo
    hints.insert("desktop-entry", Value::from(crate::note_icon::THEME_NAME));
    let reply = bus.call_method(
        Some(DAEMON),
        PATH,
        Some(DAEMON),
        "Notify",
        &(text.app, text.replace.unwrap_or(0), crate::note_icon::icon(), text.summary, text.body, actions, hints, -1i32),
    )?;
    let id: u32 = reply.body().deserialize()?;
    // the daemon that gave us the id, only his signals count
    let daemon = reply
        .header()
        .sender()
        .map(|s| OwnedUniqueName::from(s.to_owned()))
        .ok_or_else(|| zbus::Error::Failure("notification reply without sender".into()))?;
    Ok(ButtonNote { id, daemon, signals })
}

impl ButtonNote {
    /// Block until the click (the key of the button) or the close (None).
    pub(crate) fn wait(self) -> Option<String> {
        for msg in self.signals {
            let Ok(msg) = msg else { return None };
            let header = msg.header();
            if !is_from(header.message_type(), header.sender().map(|s| s.as_str()), self.daemon.as_str())
                || header.interface().map(|i| i.as_str()) != Some(DAEMON)
            {
                continue;
            }
            match header.member().map(|m| m.as_str()) {
                Some("ActionInvoked") => {
                    if let Ok((nid, key)) = msg.body().deserialize::<(u32, String)>()
                        && nid == self.id
                    {
                        return Some(key);
                    }
                }
                Some("NotificationClosed") => {
                    if let Ok((nid, _)) = msg.body().deserialize::<(u32, u32)>()
                        && nid == self.id
                    {
                        return None;
                    }
                }
                _ => {}
            }
        }
        None
    }
}

/// A signal counts only when it comes from the daemon himself.
fn is_from(kind: Type, sender: Option<&str>, daemon: &str) -> bool {
    kind == Type::Signal && sender == Some(daemon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_program_is_ignored() {
        assert!(is_from(Type::Signal, Some(":1.42"), ":1.42"));
        assert!(!is_from(Type::Signal, Some(":1.99"), ":1.42"));
        assert!(!is_from(Type::Signal, None, ":1.42"));
        assert!(!is_from(Type::MethodCall, Some(":1.42"), ":1.42"));
    }
}
