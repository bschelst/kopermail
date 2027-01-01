// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Then" of a rule: the folder to move to, as the tree of the mailbox (sub folders
//! under their parent, with the icon of the folder pane), and "New folder..." that makes
//! one right from the rule.

use lang::tr;
use gpui::{AnyElement, Context, Div, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::mailbox_ui::RuleEdit;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// each level of the tree goes this much to the right in the menu
const INDENT: f32 = 14.;
/// a folder name longer than this is cut in the menu, the tooltip-less menu would
/// get as wide as the dialog else
const NAME_MAX: usize = 48;

/// One line of the menu: depth, id, name, icon.
struct Line {
    depth: usize,
    id: String,
    name: String,
    icon: IconName,
}

fn cut(name: &str) -> String {
    if name.chars().count() <= NAME_MAX {
        return name.to_owned();
    }
    let s: String = name.chars().take(NAME_MAX - 1).collect();
    format!("{}…", s.trim_end())
}

/// The label of the button: where the mail goes, with the parents ("Move to A / B").
fn target_label(path: &str, made: Option<&(String, String)>, id: Option<&str>) -> String {
    match id {
        None => tr!("Do not move").to_owned(),
        Some(_) if !path.is_empty() => tr!("Move to {path}", path = path),
        // made here, the sync did not bring it in the list yet
        Some(id) => match made {
            Some((m, name)) if m == id => tr!("Move to {name}", name = name),
            _ => tr!("Move to a folder that is gone").to_owned(),
        },
    }
}

/// Sets something on the rule in the editor.
fn set_edit(s: &mut Shell, f: impl FnOnce(&mut RuleEdit)) {
    if let Some(e) = s.forms.rules.as_mut().and_then(|r| r.edit.as_mut()) {
        f(e);
    }
}

impl Shell {
    /// The "Then" dropdown: Do not move, New folder..., then the folder tree.
    pub(crate) fn rule_folder_menu(&self, e: &RuleEdit, cx: &mut Context<Self>) -> AnyElement {
        let lines: Vec<Line> = crate::views::folder_tree(&self.folders)
            .into_iter()
            .map(|(depth, f)| Line {
                depth,
                id: f.id.clone(),
                name: cut(&f.name),
                icon: self.folder_icon(&f.id, &f.name),
            })
            .collect();
        let chosen = e.move_to.clone();
        let path = chosen
            .as_deref()
            .map(|id| crate::views::path_in(&self.folders, id))
            .unwrap_or_default();
        let label = target_label(&path, e.made_folder.as_ref(), chosen.as_deref());
        let this = cx.entity().downgrade();
        Button::new("rule-move")
            .label(label)
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let menu = menu.item(
                    PopupMenuItem::new(tr!("Do not move"))
                        .icon(IconName::Inbox)
                        .checked(chosen.is_none())
                        .on_click(move |_, _, cx| {
                            let _ = t.update(cx, |s, cx| {
                                set_edit(s, |e| e.move_to = None);
                                cx.notify();
                            });
                        }),
                );
                let t = this.clone();
                let menu = menu
                    .item(PopupMenuItem::new(tr!("New folder…")).icon(IconName::FolderPlus).on_click(
                        move |_, window, cx| {
                            let _ = t.update(cx, |s, cx| {
                                let mut field = None;
                                set_edit(s, |e| {
                                    e.naming_folder = true;
                                    field = Some(e.folder_name.clone());
                                });
                                if let Some(f) = field {
                                    f.update(cx, |st, cx| st.focus(window, cx));
                                }
                                cx.notify();
                            });
                        },
                    ))
                    .separator();
                lines
                    .iter()
                    .fold(crate::ui::long_menu(menu), |menu, l| {
                        let (t, id) = (this.clone(), l.id.clone());
                        let (depth, name, icon) = (l.depth, l.name.clone(), l.icon);
                        let on = chosen.as_deref() == Some(l.id.as_str());
                        menu.item(
                            PopupMenuItem::element(move |_, _| {
                                // the tree: a sub folder sits under its parent
                                h_flex()
                                    .gap_2()
                                    .pl(px(INDENT * depth as f32))
                                    .child(div().flex_none().child(icon))
                                    .child(name.clone())
                            })
                            .checked(on)
                            .on_click(move |_, _, cx| {
                                let id = id.clone();
                                let _ = t.update(cx, |s, cx| {
                                    set_edit(s, |e| e.move_to = Some(id));
                                    cx.notify();
                                });
                            }),
                        )
                    })
            })
            .into_any_element()
    }

    /// Under "Then" after "New folder...": the name, where it comes, Make and Cancel.
    pub(crate) fn rule_new_folder_row(
        &self,
        e: &RuleEdit,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let inside = e
            .move_to
            .as_deref()
            .map(|id| crate::views::path_in(&self.folders, id))
            .filter(|path| !path.is_empty());
        let where_text = match &inside {
            Some(path) => tr!("The new folder comes inside {path}, the rule moves mail to it.", path = path),
            None => tr!("The new folder comes at the top of the mailbox, the rule moves mail to it.")
                .to_owned(),
        };
        v_flex()
            .gap_1()
            .pl(px(12.))
            .py_2()
            .border_l_2()
            .border_color(p.accent)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(crate::theme::spx(320.))
                            .max_w_full()
                            .child(Input::new(&e.folder_name).small()),
                    )
                    .child(
                        Button::new("rule-folder-make")
                            .label(tr!("Make folder"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.make_rule_folder(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rule-folder-cancel")
                            .label(tr!("Cancel"))
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                set_edit(this, |e| e.naming_folder = false);
                                cx.notify();
                            })),
                    ),
            )
            .child(ui::caption(where_text, p))
    }

    /// Makes the folder on the server, inside the folder chosen now (or at the top),
    /// and points the rule at it.
    fn make_rule_folder(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.forms.rules.as_ref() else {
            return;
        };
        if form.account != self.active_id {
            self.notice = Some(tr!("An other account is open now, open the rule again").into());
            return;
        }
        let Some(e) = form.edit.as_ref() else {
            return;
        };
        let name = e.folder_name.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.notice = Some(tr!("Give the new folder a name").into());
            return;
        }
        if name.chars().count() > 255 || name.contains(['/', '\\']) {
            self.notice = Some(tr!("A folder name can not have / or \\ in it").into());
            return;
        }
        if self.demo {
            self.notice = Some(tr!("Demo mode: folders are not changed").into());
            return;
        }
        let parent = e.move_to.clone();
        let made_name = name.clone();
        self.server(
            tr!("Making the folder"),
            move |h| async move {
                mail::folders::create_folder(&h, parent.as_deref(), &name).await
            },
            move |shell, id: String, cx| {
                set_edit(shell, |e| {
                    e.move_to = Some(id.clone());
                    e.made_folder = Some((id, made_name));
                    e.naming_folder = false;
                });
                shell.notice = Some(tr!("Folder made, the rule moves mail to it").into());
                shell.start_sync(std::time::Duration::ZERO, cx);
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_says_where_mail_goes() {
        assert_eq!(target_label("", None, None), "Do not move");
        assert_eq!(target_label("Work / Backups", None, Some("b")), "Move to Work / Backups");
        let made = ("n".to_owned(), "New one".to_owned());
        assert_eq!(target_label("", Some(&made), Some("n")), "Move to New one");
        assert_eq!(target_label("", Some(&made), Some("x")), "Move to a folder that is gone");
    }

    #[test]
    fn long_names_are_cut() {
        assert_eq!(cut("Inbox"), "Inbox");
        let long = "x".repeat(80);
        assert_eq!(cut(&long).chars().count(), NAME_MAX);
    }
}
