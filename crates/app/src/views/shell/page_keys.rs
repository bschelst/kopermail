// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The keys that change a mail are bound for the whole window. On an other page the mail
//! list is not on the screen, but a mail is still selected in it: Delete on People threw
//! that one away.

use super::*;

/// What the Delete key is about.
#[derive(Debug, PartialEq, Eq)]
enum DeleteOf {
    Mail,
    Contact(String),
    Nothing,
}

fn delete_of(view: &View, writing: bool, contact: Option<&str>) -> DeleteOf {
    match (view, contact) {
        (View::Mail, _) if list_shown(view, writing) => DeleteOf::Mail,
        (View::People, Some(id)) => DeleteOf::Contact(id.to_owned()),
        _ => DeleteOf::Nothing,
    }
}

/// The mail list can be seen: on the mail page, and no mail being written in a tab over it.
fn list_shown(view: &View, writing: bool) -> bool {
    *view == View::Mail && !writing
}

impl Shell {
    /// The keys of the mail list may do something, see `list_shown`.
    pub(crate) fn list_has_keys(&self) -> bool {
        list_shown(&self.view, self.compose_active.is_some())
    }

    /// Run `f` for a key of the mail list, only when that list is on the screen.
    pub(super) fn mail_key(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Context<Self>)) {
        if self.list_has_keys() {
            f(self, cx);
        } else {
            cx.propagate();
        }
    }

    /// Not while you write in a tab over it: Ctrl+R answered a mail you did not see.
    pub(super) fn reply_key(&mut self, make: fn(String) -> ComposeKind, cx: &mut Context<Self>) {
        self.mail_key(cx, |s, cx| {
            if let Some(k) = s.reply_kind(make) {
                s.open_compose(k, cx);
            }
        });
    }

    pub(super) fn delete_key(&mut self, permanent: bool, cx: &mut Context<Self>) {
        match delete_of(&self.view, self.compose_active.is_some(), self.people.open.as_deref()) {
            DeleteOf::Mail => self.delete_targets(permanent, cx),
            // asks first, with the name in the question
            DeleteOf::Contact(id) => self.delete_contact(id, cx),
            DeleteOf::Nothing => cx.propagate(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_never_takes_a_mail_that_is_not_on_the_screen() {
        assert_eq!(delete_of(&View::Mail, false, Some("c1")), DeleteOf::Mail);
        assert_eq!(delete_of(&View::People, false, Some("c1")), DeleteOf::Contact("c1".into()));
        assert_eq!(delete_of(&View::People, false, None), DeleteOf::Nothing);
        for view in [View::Calendar, View::Org, View::Drive, View::Todo, View::Stats] {
            assert_eq!(delete_of(&view, false, Some("c1")), DeleteOf::Nothing, "{view:?}");
        }
    }

    #[test]
    fn a_mail_being_written_over_the_list_keeps_the_keys_off_it() {
        assert_eq!(delete_of(&View::Mail, true, None), DeleteOf::Nothing);
        assert_eq!(delete_of(&View::Mail, true, Some("c1")), DeleteOf::Nothing);
        // the tab stays open behind the People page, a contact can go
        assert_eq!(delete_of(&View::People, true, Some("c1")), DeleteOf::Contact("c1".into()));
        assert!(list_shown(&View::Mail, false));
        assert!(!list_shown(&View::Mail, true));
        assert!(!list_shown(&View::Calendar, false));
    }
}
