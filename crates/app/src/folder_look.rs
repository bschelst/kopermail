// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The outlook items of the folder menu that were missing: Change colour, Change
//! folder count, Move, Move up and Move down. Colour, count and order are only on
//! this computer, Move goes to the server.

use lang::tr;
use gpui::{Context, Styled as _, WeakEntity, Window};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use outlook_core::Folder;
use settings::FolderCount;

use crate::state::Shell;
use crate::theme::Palette;

/// the well-known name outlook takes for the top of the mailbox
const TOP_OF_MAILBOX: &str = "msgfolderroot";

/// hsl of the palette to 0xRRGGBB, that is what the settings keep
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> u32 {
    let c: gpui::Rgba = gpui::hsla(h, s, l, 1.).into();
    let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (ch(c.r) << 16) | (ch(c.g) << 8) | ch(c.b)
}

impl Shell {
    /// The colour of the folder icon: the own colour of the folder, else as before.
    pub(crate) fn folder_tint(&self, account: &str, folder: &str, p: &Palette) -> gpui::Hsla {
        match self
            .settings
            .general
            .folder_look(account, folder)
            .and_then(|l| l.color)
        {
            Some(c) => gpui::rgb(c).into(),
            None => self.icon_tint(account, p),
        }
    }

    fn set_folder_color(&mut self, account: String, folder: String, color: Option<u32>, cx: &mut Context<Self>) {
        self.update_settings(
            move |st| st.general.set_folder_look(&account, &folder, |l| l.color = color),
            cx,
        );
        cx.notify();
    }

    fn set_folder_count(&mut self, account: String, folder: String, count: FolderCount, cx: &mut Context<Self>) {
        self.update_settings(
            move |st| st.general.set_folder_look(&account, &folder, |l| l.count = count),
            cx,
        );
        cx.notify();
    }

    /// The brothers as the pane shows them now (the hidden ones not).
    fn pane_siblings(&self, account: &str, folder: &str) -> Vec<String> {
        let shown = self.shown_folders(account);
        let order = self.settings.general.folder_order_of(account);
        crate::views::folders::siblings_in_pane(&shown, order, folder)
    }

    pub(crate) fn can_step_folder(&self, account: &str, folder: &str, up: bool) -> bool {
        settings::moved(&self.pane_siblings(account, folder), folder, up).is_some()
    }

    /// Move up / Move down: one place between its brothers, only here.
    fn step_folder(&mut self, account: String, folder: String, up: bool, cx: &mut Context<Self>) {
        let siblings = self.pane_siblings(&account, &folder);
        let Some(moved) = settings::moved(&siblings, &folder, up) else {
            return;
        };
        // the order of the other levels stays, these brothers go behind it in the new
        // order; only the place between brothers counts so that is the same
        let mut ids: Vec<String> = self
            .settings
            .general
            .folder_order_of(&account)
            .iter()
            .filter(|id| !siblings.contains(id))
            .cloned()
            .collect();
        ids.extend(moved);
        self.update_settings(move |st| st.general.set_folder_order(&account, ids), cx);
        cx.notify();
    }

    /// Where a folder can go with Move: every shown folder but itself and what is
    /// below it, the one it is in now neither.
    /// The bool: it is a top folder already, so "Top of the mailbox" is no choice.
    fn move_targets_for(&self, folder: &str) -> (Vec<(String, String)>, bool) {
        let shown = self.shown_folders(&self.active_id);
        let parent = shown
            .iter()
            .find(|f| f.id == folder)
            .and_then(|f| f.parent_id.clone())
            .filter(|p| shown.iter().any(|f| &f.id == p));
        let at_top = parent.is_none();
        let order = self.settings.general.folder_order_of(&self.active_id);
        let targets = crate::views::folders::tree_ordered(&shown, order)
            .into_iter()
            .filter(|(_, f)| f.id != folder && Some(&f.id) != parent.as_ref())
            .filter(|(_, f)| !self.folder_below(&f.id, folder, &shown))
            .map(|(depth, f)| (f.id.clone(), format!("{}{}", "   ".repeat(depth), f.name)))
            .collect();
        (targets, at_top)
    }

    fn folder_below(&self, id: &str, ancestor: &str, all: &[Folder]) -> bool {
        let mut cur = id.to_owned();
        // bounded by the folder count, a loop in the cache can not hang
        for _ in 0..=all.len() {
            let Some(p) = all.iter().find(|f| f.id == cur).and_then(|f| f.parent_id.clone()) else {
                return false;
            };
            if p == ancestor {
                return true;
            }
            cur = p;
        }
        false
    }

    /// Move a folder under an other one, or to the top (None), after a yes.
    fn ask_move_folder(&mut self, folder: String, onto: Option<String>, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let name_of = |id: &str| {
            self.folders
                .iter()
                .find(|f| f.id == id)
                .map(|f| f.name.clone())
                .unwrap_or_default()
        };
        let name = name_of(&folder);
        let (where_to, dest) = match &onto {
            Some(id) => (tr!("under \"{name}\"", name = name_of(id)), id.clone()),
            None => (tr!("to the top of the mailbox").to_owned(), TOP_OF_MAILBOX.to_owned()),
        };
        self.ask(
            tr!("Move \"{name}\"?", name = name),
            tr!("The folder and everything in it go {where_to}.", where_to = where_to),
            tr!("Move"),
            false,
            move |s, cx| {
                s.server(
                    tr!("Moving the folder"),
                    move |h| async move { mail::folders::move_folder(&h, &folder, &dest).await },
                    |shell, _, cx| {
                        shell.notice = Some(tr!("Folder moved").into());
                        shell.start_sync(std::time::Duration::ZERO, cx);
                    },
                    cx,
                );
            },
            cx,
        );
    }

    /// The new items, in the place outlook has them. `fixed`: inbox, sent and the
    /// other well-known ones, those can not move.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn folder_look_items(
        menu: PopupMenu,
        this: WeakEntity<Shell>,
        account: String,
        folder: String,
        fixed: bool,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let (can_up, can_down, (targets, at_top), look) = this
            .upgrade()
            .map(|s| {
                let s = s.read(cx);
                let look = s.settings.general.folder_look(&account, &folder).cloned();
                (
                    s.can_step_folder(&account, &folder, true),
                    s.can_step_folder(&account, &folder, false),
                    // Move is for the open account only, like drag and drop
                    if !fixed && account == s.active_id { s.move_targets_for(&folder) } else { (Vec::new(), true) },
                    look,
                )
            })
            .unwrap_or_default();
        let color = look.as_ref().and_then(|l| l.color);
        let count = look.map(|l| l.count).unwrap_or_default();
        let step = |label: &'static str, icon: IconName, up: bool, can: bool| {
            let (t, a, f) = (this.clone(), account.clone(), folder.clone());
            PopupMenuItem::new(label).icon(icon).disabled(!can).on_click(move |_, _, cx| {
                let _ = t.update(cx, |s, cx| s.step_folder(a.clone(), f.clone(), up, cx));
            })
        };
        let (tc, ac, fc) = (this.clone(), account.clone(), folder.clone());
        let (tn, an, fnn) = (this.clone(), account.clone(), folder.clone());
        let (tm, fm) = (this.clone(), folder.clone());
        let menu = menu
            .submenu_with_icon(Some(IconName::Palette.into()), lang::tr!("Change colour"), window, cx, move |m, _, _| {
                color_items(m, &tc, &ac, &fc, color)
            })
            .submenu_with_icon(Some(IconName::Hash.into()), lang::tr!("Change folder count"), window, cx, move |m, _, _| {
                count_items(m, &tn, &an, &fnn, count)
            });
        let menu = if targets.is_empty() && at_top {
            menu.item(PopupMenuItem::new(lang::tr!("Move")).icon(IconName::FolderInput).disabled(true))
        } else {
            menu.submenu_with_icon(Some(IconName::FolderInput.into()), lang::tr!("Move"), window, cx, move |m, _, _| {
                move_items(m, &tm, &fm, &targets, at_top)
            })
        };
        menu.item(step(lang::tr!("Move up"), IconName::ArrowUp, true, can_up))
            .item(step(lang::tr!("Move down"), IconName::ArrowDown, false, can_down))
    }
}

fn color_items(m: PopupMenu, this: &WeakEntity<Shell>, account: &str, folder: &str, now: Option<u32>) -> PopupMenu {
    // a ring in the colour self, like the swatches of outlook; the menu draws its check
    // only without icon, so the chosen one gets a ring with a check in it
    let pick = |label: String, color: Option<u32>| {
        let (t, a, f) = (this.clone(), account.to_owned(), folder.to_owned());
        let chosen = now == color;
        let item = PopupMenuItem::new(label);
        let item = match color {
            Some(c) => {
                let name = if chosen { IconName::CircleCheck } else { IconName::Circle };
                let tint: gpui::Hsla = gpui::rgb(c).into();
                item.icon(gpui_kit::component::Icon::new(name).text_color(tint))
            }
            None if chosen => item.icon(IconName::CircleCheck),
            None => item.icon(IconName::CircleOff),
        };
        item.on_click(move |_, _, cx| {
            let _ = t.update(cx, |s, cx| s.set_folder_color(a.clone(), f.clone(), color, cx));
        })
    };
    let m = m.item(pick(lang::tr!("No colour").into(), None)).separator();
    crate::views::folders::ACCOUNT_PALETTE
        .iter()
        .fold(m, |m, (name, h, s, l)| m.item(pick(lang::text(name).into(), Some(hsl_to_rgb(*h, *s, *l)))))
}

fn count_items(m: PopupMenu, this: &WeakEntity<Shell>, account: &str, folder: &str, now: FolderCount) -> PopupMenu {
    [
        (lang::tr!("Show unread count"), FolderCount::Unread),
        (lang::tr!("Show total count"), FolderCount::Total),
        (lang::tr!("Show no count"), FolderCount::None),
        (lang::tr!("Default"), FolderCount::Auto),
    ]
    .into_iter()
    .fold(m, |m, (label, count)| {
        let (t, a, f) = (this.clone(), account.to_owned(), folder.to_owned());
        m.item(PopupMenuItem::new(label).checked(now == count).on_click(move |_, _, cx| {
            let _ = t.update(cx, |s, cx| s.set_folder_count(a.clone(), f.clone(), count, cx));
        }))
    })
}

fn move_items(
    m: PopupMenu,
    this: &WeakEntity<Shell>,
    folder: &str,
    targets: &[(String, String)],
    at_top: bool,
) -> PopupMenu {
    let item = |label: String, onto: Option<String>| {
        let (t, f) = (this.clone(), folder.to_owned());
        PopupMenuItem::new(label).icon(IconName::Folder).on_click(move |_, _, cx| {
            let _ = t.update(cx, |s, cx| s.ask_move_folder(f.clone(), onto.clone(), cx));
        })
    };
    let m = crate::ui::long_menu(m);
    let m = if at_top { m } else { m.item(item(lang::tr!("Top of the mailbox").into(), None)).separator() };
    targets
        .iter()
        .fold(m, |m, (id, name)| m.item(item(name.clone(), Some(id.clone()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_colours_come_out_as_rgb() {
        assert_eq!(hsl_to_rgb(0., 0., 0.), 0x000000);
        assert_eq!(hsl_to_rgb(0., 0., 1.), 0xFFFFFF);
        assert_eq!(hsl_to_rgb(0., 1., 0.5), 0xFF0000);
    }
}
