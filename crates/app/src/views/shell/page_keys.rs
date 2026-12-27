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

fn delete_of(view: &View, contact: Option<&str>) -> DeleteOf {
    match (view, contact) {
        (View::Mail, _) => DeleteOf::Mail,
        (View::People, Some(id)) => DeleteOf::Contact(id.to_owned()),
        _ => DeleteOf::Nothing,
    }
}

impl Shell {
    /// Run `f` for a key of the mail list, only when that list is on the screen.
    pub(super) fn mail_key(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Context<Self>)) {
        if self.view == View::Mail {
            f(self, cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn delete_key(&mut self, permanent: bool, cx: &mut Context<Self>) {
        match delete_of(&self.view, self.people.open.as_deref()) {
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
        assert_eq!(delete_of(&View::Mail, Some("c1")), DeleteOf::Mail);
        assert_eq!(delete_of(&View::People, Some("c1")), DeleteOf::Contact("c1".into()));
        assert_eq!(delete_of(&View::People, None), DeleteOf::Nothing);
        for view in [View::Calendar, View::Org, View::Drive, View::Todo, View::Stats] {
            assert_eq!(delete_of(&view, Some("c1")), DeleteOf::Nothing, "{view:?}");
        }
    }
}
