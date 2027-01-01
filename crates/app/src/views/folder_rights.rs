// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Permissions" of the folder menu: who can open this folder. Only to look at, there is
//! nothing here that changes a permission.

use lang::{tr, trn};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::component::{h_flex, v_flex};
use mail::folder_rights::{FolderRight, Who};

use crate::state::Shell;
use crate::theme::{Palette, spx};

/// a longer list scrolls
const LIST_H: f32 = 320.;
/// the column with the permission
const LEVEL_W: f32 = 170.;

/// What the window shows.
#[derive(Clone, Debug)]
pub(crate) struct RightsCard {
    pub name: String,
    /// the account of the folder, also the line "You"
    pub address: String,
    pub rights: Vec<FolderRight>,
}

/// The level in normal words, with what is special about it. One we do not know stays as
/// the server calls it.
fn level_text(level: &str) -> (&str, &'static str) {
    match level {
        "None" => (tr!("No access"), ""),
        "Owner" => (tr!("Owner"), ""),
        "PublishingEditor" => (tr!("Can edit"), tr!("also subfolders")),
        "Editor" => (tr!("Can edit"), ""),
        "PublishingAuthor" => (tr!("Can add"), tr!("edits only their own, also subfolders")),
        "Author" => (tr!("Can add"), tr!("edits only their own")),
        "NoneditingAuthor" => (tr!("Can add"), tr!("deletes only their own")),
        "Reviewer" => (tr!("Can read"), ""),
        "Contributor" => (tr!("Can add"), tr!("can not read")),
        "Custom" => (tr!("Custom"), tr!("own mix of permissions")),
        other => (other, ""),
    }
}

/// How open the folder is, for the line on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sharing {
    /// nobody but the owner
    Private,
    /// this many people by name
    People(usize),
    /// also people who are not in the list
    Everyone,
}

fn sharing(list: &[FolderRight]) -> Sharing {
    let open = list.iter().filter(|r| !r.is_none());
    if open.clone().any(|r| !matches!(r.who, Who::Person { .. })) {
        return Sharing::Everyone;
    }
    match open.count() {
        0 => Sharing::Private,
        n => Sharing::People(n),
    }
}

impl Sharing {
    fn text(self) -> String {
        match self {
            Self::Private => tr!("Not shared. Nobody else is listed with access.").into(),
            Self::People(n) => trn!(n, "Shared with {n} person.", "Shared with {n} people."),
            Self::Everyone => {
                tr!("Open to everyone, also to people who are not in this list.").into()
            }
        }
    }
}

/// One line of the table: name, the address after it, and the permission.
fn row(who: &str, address: &str, (level, special): (&str, &'static str), p: &Palette) -> Div {
    let off = level == level_text("None").0;
    let what = if special.is_empty() { level.to_owned() } else { format!("{level}, {special}") };
    h_flex()
        .py_1()
        .gap_3()
        .items_start()
        .text_sm()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(SharedString::from(who.to_owned())))
                .when(!address.is_empty(), |c| {
                    c.child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .truncate()
                            .child(SharedString::from(address.to_owned())),
                    )
                }),
        )
        .child(
            div()
                .flex_none()
                .w(spx(LEVEL_W))
                .when(off, |d| d.text_color(p.muted))
                .child(SharedString::from(what)),
        )
}

/// People first, then the two lines for all others, each in the order of the server.
fn in_order(list: &[FolderRight]) -> impl Iterator<Item = &FolderRight> {
    let person = |r: &&FolderRight| matches!(r.who, Who::Person { .. });
    list.iter().filter(person).chain(list.iter().filter(move |r| !person(r)))
}

fn right_row(r: &FolderRight, p: &Palette) -> Div {
    let (who, address) = match &r.who {
        Who::Default => (tr!("Everyone else"), ""),
        Who::Anonymous => (tr!("People who are not signed in"), ""),
        Who::Person { name, address } if name.is_empty() || name == address => (address.as_str(), ""),
        Who::Person { name, address } => (name.as_str(), address.as_str()),
    };
    row(who, address, level_text(&r.level), p)
}

/// The inside of the window: one sentence, then who may do what.
pub(crate) fn body(c: &RightsCard, p: &Palette) -> Div {
    let how = sharing(&c.rights);
    let top = h_flex()
        .pb_1()
        .gap_3()
        .border_b_1()
        .border_color(p.border)
        .text_xs()
        .text_color(p.muted)
        .child(div().flex_1().child(tr!("Name")))
        .child(div().flex_none().w(spx(LEVEL_W)).child(tr!("Permission")));
    let list = v_flex()
        .id("folder-rights")
        .max_h(spx(LIST_H))
        .overflow_y_scroll()
        .pt_1()
        .child(row(tr!("You"), &c.address, level_text("Owner"), p))
        .children(in_order(&c.rights).map(|r| right_row(r, p)));
    v_flex()
        .px(px(crate::dialog::POPUP_PAD))
        .pt_1()
        .pb_4()
        .gap_3()
        .child(
            div()
                .text_sm()
                .when(how == Sharing::Everyone, |d| d.text_color(p.danger))
                .child(how.text()),
        )
        .child(v_flex().child(top).child(list))
}

impl Shell {
    /// The permissions can be read for this account: a personal outlook.com one for now.
    pub(crate) fn can_show_rights(&self, account: &str) -> bool {
        self.demo || self.handle_for(account).is_some_and(|h| h.is_personal())
    }

    pub(crate) fn show_folder_rights(&mut self, account: &str, id: String, cx: &mut Context<Self>) {
        let other = self.others.iter().find(|o| o.id == account);
        let (folders, address) = match other {
            Some(o) => (&o.folders, o.address.clone()),
            None => (&self.folders, self.active_address()),
        };
        let name = folders
            .iter()
            .find(|f| f.id == id)
            .map_or_else(|| tr!("Folder").to_owned(), |f| f.name.clone());
        let card = RightsCard { name, address, rights: Vec::new() };
        if self.demo {
            self.inform_rights(RightsCard { rights: demo_rights(&card.name), ..card }, cx);
            return;
        }
        let Some(handle) = self.handle_for(account) else {
            self.notice = Some(tr!("Permissions: sign in first").into());
            return;
        };
        self.server_via(
            handle,
            tr!("Reading the permissions"),
            move |h| async move { mail::folder_rights::folder_rights(&h, &id).await },
            move |s, rights, cx| {
                // the answer took a moment, a question that is open by now stays
                if s.dialog.is_some() {
                    s.notice = Some(tr!("Permissions: close the open window and try again").into());
                    return;
                }
                s.inform_rights(RightsCard { rights, ..card }, cx)
            },
            cx,
        );
    }
}

/// The demo has one of each: Inbox shared, Drafts open to everyone, the rest private.
fn demo_rights(folder: &str) -> Vec<FolderRight> {
    let one = |who, level: &str| FolderRight { who, level: level.into() };
    let person = |name: &str, address: &str| Who::Person { name: name.into(), address: address.into() };
    let mut list = vec![
        one(Who::Default, if folder == "Drafts" { "Reviewer" } else { "None" }),
        one(Who::Anonymous, "None"),
    ];
    if folder == "Inbox" {
        list.push(one(person("Ann Peeters", "ann@example.com"), "Reviewer"));
        list.push(one(person("Alex Mertens", "alex.mertens@example.com"), "Author"));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn right(who: Who, level: &str) -> FolderRight {
        FolderRight { who, level: level.into() }
    }

    fn ann() -> Who {
        Who::Person { name: "Ann".into(), address: "ann@example.com".into() }
    }

    #[test]
    fn only_the_owner_is_private() {
        assert_eq!(sharing(&[]), Sharing::Private);
        let closed = [right(Who::Default, "None"), right(Who::Anonymous, "None"), right(ann(), "None")];
        assert_eq!(sharing(&closed), Sharing::Private);
    }

    #[test]
    fn people_are_counted_without_the_closed_ones() {
        let list = [right(ann(), "Reviewer"), right(ann(), "None"), right(Who::Default, "None")];
        assert_eq!(sharing(&list), Sharing::People(1));
        assert_eq!(Sharing::People(1).text(), "Shared with 1 person.");
        assert_eq!(Sharing::People(3).text(), "Shared with 3 people.");
    }

    #[test]
    fn an_open_default_is_never_called_private() {
        for who in [Who::Default, Who::Anonymous] {
            assert_eq!(sharing(&[right(ann(), "Editor"), right(who, "Custom")]), Sharing::Everyone);
        }
    }

    #[test]
    fn people_come_before_the_rest() {
        let list = [right(Who::Default, "None"), right(ann(), "Editor"), right(Who::Anonymous, "None")];
        let who: Vec<_> = in_order(&list).map(|r| r.who.clone()).collect();
        assert_eq!(who, [ann(), Who::Default, Who::Anonymous]);
    }

    #[test]
    fn a_level_we_do_not_know_stays_as_it_is() {
        assert_eq!(level_text("Something"), ("Something", ""));
    }
}
