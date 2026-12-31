// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Hide folder": a folder (with its subfolders) out of the folder pane and the
//! Move to lists. Only here on this computer, by folder id so a rename keeps it.
//! The folder keeps syncing and its mail stays in search. Inbox, Drafts, Sent,
//! Deleted, Junk, Archive and the Outbox can never be hidden.

use lang::tr;
use std::collections::{HashMap, HashSet};

use gpui::{Context, Div, ParentElement as _, SharedString, Styled as _, div, prelude::*};
use outlook_core::Folder;

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// folders per page of the list in the settings
const PER_PAGE: usize = 20;

/// The well-known folders (ranks 0..=5: inbox, drafts, sent, deleted, junk, archive)
/// and the outbox. These always stay.
pub(crate) fn is_protected(id: &str, ranks: &HashMap<String, u32>) -> bool {
    id == crate::accounts::OUTBOX || ranks.get(id).is_some_and(|r| *r <= 5)
}

/// The folders without the hidden ones and everything below them. A protected
/// folder stays always, also under a hidden parent (it shows at the top then).
pub(crate) fn visible(
    folders: &[Folder],
    hidden: &HashSet<String>,
    ranks: &HashMap<String, u32>,
) -> Vec<Folder> {
    if hidden.is_empty() {
        return folders.to_vec();
    }
    let parent: HashMap<&str, &str> = folders
        .iter()
        .filter_map(|f| f.parent_id.as_deref().map(|p| (f.id.as_str(), p)))
        .collect();
    let gone = |id: &str| hidden.contains(id) && !is_protected(id, ranks);
    folders
        .iter()
        .filter(|f| {
            if is_protected(&f.id, ranks) {
                return true;
            }
            // up the tree, at most as many steps as folders: a loop in the cache can not hang
            let mut cur = f.id.as_str();
            for _ in 0..=folders.len() {
                if gone(cur) {
                    return false;
                }
                match parent.get(cur) {
                    Some(p) => cur = p,
                    None => break,
                }
            }
            true
        })
        .cloned()
        .collect()
}

/// Folders not hidden by themselves but by a hidden parent above them.
pub(crate) fn hidden_by_parent(
    folders: &[Folder],
    hidden: &HashSet<String>,
    ranks: &HashMap<String, u32>,
) -> HashSet<String> {
    let shown = visible(folders, hidden, ranks);
    let shown: HashSet<&str> = shown.iter().map(|f| f.id.as_str()).collect();
    folders
        .iter()
        .filter(|f| !shown.contains(f.id.as_str()) && !hidden.contains(&f.id))
        .map(|f| f.id.clone())
        .collect()
}

impl Shell {
    /// The folders and the well-known ranks of one account, as loaded now.
    fn folders_and_ranks(&self, account: &str) -> Option<(&[Folder], &HashMap<String, u32>)> {
        if account == self.active_id {
            return Some((&self.folders, &self.folder_ranks));
        }
        self.others
            .iter()
            .find(|o| o.id == account)
            .map(|o| (o.folders.as_slice(), &o.ranks))
    }

    /// The folders of an account the folder pane and the Move to lists show.
    pub(crate) fn shown_folders(&self, account: &str) -> Vec<Folder> {
        let Some((folders, ranks)) = self.folders_and_ranks(account) else {
            return Vec::new();
        };
        let hidden: HashSet<String> = self
            .settings
            .general
            .hidden_of(account)
            .into_iter()
            .collect();
        visible(folders, &hidden, ranks)
    }

    /// Is this folder in the folder pane, so not hidden by itself or by a parent.
    /// For the Favorites, they follow the same rule.
    pub(crate) fn is_folder_shown(&self, account: &str, folder: &str) -> bool {
        if self.settings.general.hidden_of(account).is_empty() {
            return true;
        }
        self.shown_folders(account).iter().any(|f| f.id == folder)
    }

    /// Can this folder go away? Not the well-known ones.
    pub(crate) fn can_hide_folder(&self, account: &str, folder: &str) -> bool {
        self.folders_and_ranks(account)
            .is_some_and(|(_, ranks)| !is_protected(folder, ranks))
    }

    pub(crate) fn set_folder_hidden(
        &mut self,
        account: String,
        folder: String,
        hidden: bool,
        cx: &mut Context<Self>,
    ) {
        if hidden && !self.can_hide_folder(&account, &folder) {
            self.notice = Some("This folder is always shown".into());
            cx.notify();
            return;
        }
        let name = self
            .folders_and_ranks(&account)
            .and_then(|(fs, _)| fs.iter().find(|f| f.id == folder))
            .map(|f| f.name.clone())
            .unwrap_or_else(|| tr!("The folder").into());
        self.update_settings(
            move |st| st.general.set_folder_hidden(&account, &folder, hidden),
            cx,
        );
        if hidden {
            // on the page with the list itself a pointer to it is odd
            let on_page = matches!(
                self.view,
                crate::state::View::Settings(crate::settings::Section::Account)
            );
            self.notice = Some(if on_page {
                "Folder hidden".into()
            } else {
                format!(
                    "\"{name}\" is hidden. Right-click the account > Hidden folders shows it again"
                )
            });
        } else {
            // else the "is hidden" line of before stayed standing
            self.notice = Some(format!("\"{name}\" is shown again"));
        }
        cx.notify();
    }

    /// (id, name) of the hidden folders of a account, for its right-click menu. A folder
    /// not in the cache (yet) still gets a line, else it could never come back.
    pub(crate) fn hidden_folder_names(&self, account: &str) -> Vec<(String, String)> {
        let folders = self
            .folders_and_ranks(account)
            .map(|(f, _)| f)
            .unwrap_or(&[]);
        let mut out: Vec<(String, String)> = self
            .settings
            .general
            .hidden_of(account)
            .into_iter()
            .map(|id| {
                let name = folders
                    .iter()
                    .find(|f| f.id == id)
                    .map(|f| f.name.clone())
                    .unwrap_or_else(|| tr!("Folder not synced yet").to_owned());
                (id, name)
            })
            .collect();
        out.sort_by_key(|a| a.1.to_lowercase());
        out
    }

    /// Every hidden folder of the account back in the folder pane.
    pub(crate) fn show_all_folders(&mut self, account: String, cx: &mut Context<Self>) {
        self.update_settings(
            move |st| {
                for id in st.general.hidden_of(&account) {
                    st.general.set_folder_hidden(&account, &id, false);
                }
            },
            cx,
        );
        self.notice = Some("All folders are shown again".into());
        cx.notify();
    }

    /// Settings > Account: every folder of the open account with a switch, in pages.
    pub(crate) fn hidden_folders_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let account = self.active_id.clone();
        let rows = crate::views::folder_tree(&self.folders);
        let pages = rows.len().div_ceil(PER_PAGE).max(1);
        let page_no = self.hidden_folder_page.min(pages - 1);
        let hidden: HashSet<String> = self
            .settings
            .general
            .hidden_of(&account)
            .into_iter()
            .collect();
        let hidden_n = hidden.len();
        let under_hidden = hidden_by_parent(&self.folders, &hidden, &self.folder_ranks);
        let mut col = div()
            .flex()
            .flex_col()
            .child(ui::section_title(
                tr!("Hidden folders of {account}", account = self.account_name(&account)),
                p,
            ))
            .child(ui::caption(
                tr!(
                    "Folders of this account in the folder pane and the Move to lists. A hidden \
                     folder takes its subfolders with it, keeps syncing and its mail still shows \
                     in search. {hidden_n} hidden now.", hidden_n = hidden_n
                ),
                p,
            ));
        if rows.is_empty() {
            return col.child(ui::caption(
                tr!("No folders cached yet. They appear after the first sync."),
                p,
            ));
        }
        for (i, (depth, f)) in rows
            .iter()
            .enumerate()
            .skip(page_no * PER_PAGE)
            .take(PER_PAGE)
        {
            let label = format!("{}{}", "    ".repeat(*depth), f.name);
            let id = (SharedString::from("hidden-folder"), i);
            if is_protected(&f.id, &self.folder_ranks) {
                // no switch: it looks like it can be turned off and it can not
                col = col.child(ui::row(label, None, ui::meta(tr!("Always shown"), p), p));
                continue;
            }
            // a switch here would say "shown" while the folder is gone with its parent
            if under_hidden.contains(&f.id) {
                col = col.child(
                    ui::toggle_row(id, &label, Some(tr!("Hidden (parent hidden)")), false, p)
                        .cursor_default(),
                );
                continue;
            }
            let shown = !hidden.contains(&f.id);
            let (a, folder) = (account.clone(), f.id.clone());
            col = col.child(
                ui::toggle_row(id, &label, None, shown, p).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.set_folder_hidden(a.clone(), folder.clone(), shown, cx)
                    },
                )),
            );
        }
        if pages > 1 {
            col = col.child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .py_2()
                    .child(ui::meta(tr!("Page {n} of {pages}", n = page_no + 1, pages = pages), p))
                    .child(
                        ui::button(("hidden-folders-prev", 0usize), tr!("Previous"), false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.hidden_folder_page = page_no.saturating_sub(1);
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        ui::button(("hidden-folders-next", 1usize), tr!("Next"), false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.hidden_folder_page = (page_no + 1).min(pages - 1);
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: &str, parent: Option<&str>) -> Folder {
        Folder {
            id: id.into(),
            name: id.into(),
            parent_id: parent.map(str::to_owned),
            ..Folder::default()
        }
    }

    fn ids(v: &[Folder]) -> Vec<&str> {
        v.iter().map(|f| f.id.as_str()).collect()
    }

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn hidden_folder_takes_its_subfolders() {
        let all = vec![
            f("inbox", None),
            f("a", None),
            f("a1", Some("a")),
            f("a11", Some("a1")),
            f("b", None),
        ];
        let ranks: HashMap<String, u32> = [("inbox".to_owned(), 0)].into();
        assert_eq!(
            ids(&visible(&all, &set(&[]), &ranks)),
            vec!["inbox", "a", "a1", "a11", "b"]
        );
        assert_eq!(
            ids(&visible(&all, &set(&["a"]), &ranks)),
            vec!["inbox", "b"]
        );
        assert_eq!(
            ids(&visible(&all, &set(&["a1"]), &ranks)),
            vec!["inbox", "a", "b"]
        );
    }

    #[test]
    fn well_known_folders_never_hide() {
        let all = vec![
            f("inbox", None),
            f("sent", Some("inbox")),
            f("x", None),
            f("junk", Some("x")),
        ];
        let ranks: HashMap<String, u32> = [
            ("inbox".to_owned(), 0),
            ("sent".to_owned(), 2),
            ("junk".to_owned(), 4),
        ]
        .into();
        // inbox in the list does nothing, junk under a hidden parent stays
        assert_eq!(
            ids(&visible(&all, &set(&["inbox", "x"]), &ranks)),
            vec!["inbox", "sent", "junk"]
        );
        assert!(is_protected(crate::accounts::OUTBOX, &ranks));
        assert!(is_protected("sent", &ranks));
        assert!(!is_protected("x", &ranks));
        let odd: HashMap<String, u32> = [("y".to_owned(), 9)].into();
        assert!(!is_protected("y", &odd));
    }

    #[test]
    fn subfolders_of_a_hidden_parent_are_marked() {
        let all = vec![
            f("inbox", None),
            f("a", None),
            f("a1", Some("a")),
            f("a11", Some("a1")),
            f("b", None),
        ];
        let ranks: HashMap<String, u32> = [("inbox".to_owned(), 0)].into();
        assert_eq!(
            hidden_by_parent(&all, &set(&["a"]), &ranks),
            set(&["a1", "a11"])
        );
        // a1 hidden by itself too: it has its own switch
        assert_eq!(
            hidden_by_parent(&all, &set(&["a", "a1"]), &ranks),
            set(&["a11"])
        );
        assert!(hidden_by_parent(&all, &set(&[]), &ranks).is_empty());
    }

    #[test]
    fn a_loop_in_the_parents_does_not_hang() {
        let all = vec![f("a", Some("b")), f("b", Some("a")), f("c", None)];
        let ranks = HashMap::new();
        assert_eq!(
            ids(&visible(&all, &set(&["zzz"]), &ranks)),
            vec!["a", "b", "c"]
        );
        assert_eq!(ids(&visible(&all, &set(&["a"]), &ranks)), vec!["c"]);
    }
}
