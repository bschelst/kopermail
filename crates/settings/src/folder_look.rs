// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How a folder looks in the pane, only on this computer: a colour, which number it
//! shows and its place between its brothers (Move up / Move down), like outlook.

use serde::{Deserialize, Serialize};

/// The number next to a folder name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderCount {
    /// unread, drafts show the total, like before
    #[default]
    Auto,
    Unread,
    Total,
    None,
}

/// The colour and the count of one folder. A folder without a entry is as always.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderLook {
    pub account: String,
    pub folder: String,
    /// 0xRRGGBB, none is the normal text colour
    pub color: Option<u32>,
    pub count: FolderCount,
}

/// The folder ids of one account in the order the user put them. Folders that are not
/// in it keep the server order, after the ones that are.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderOrder {
    pub account: String,
    pub ids: Vec<String>,
}

pub const MAX_FOLDER_LOOKS: usize = 2000;
/// per account, a mailbox with more folders than this has no use for a hand order
pub const MAX_ORDERED_FOLDERS: usize = 5000;
pub const MAX_ORDER_ACCOUNTS: usize = 100;

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
}

pub(crate) fn clean_looks(list: Vec<FolderLook>) -> Vec<FolderLook> {
    let mut out: Vec<FolderLook> = Vec::new();
    for l in list {
        let dup = out
            .iter()
            .any(|o| o.account == l.account && o.folder == l.folder);
        let plain = l.color.is_none() && l.count == FolderCount::Auto;
        if id_ok(&l.account) && id_ok(&l.folder) && !dup && !plain {
            let color = l.color.map(|c| c & 0x00FF_FFFF);
            out.push(FolderLook { color, ..l });
        }
        if out.len() >= MAX_FOLDER_LOOKS {
            break;
        }
    }
    out
}

pub(crate) fn clean_orders(list: Vec<FolderOrder>) -> Vec<FolderOrder> {
    let mut out: Vec<FolderOrder> = Vec::new();
    for o in list {
        if !id_ok(&o.account) || out.iter().any(|x| x.account == o.account) {
            continue;
        }
        let mut ids: Vec<String> = Vec::new();
        for id in o.ids {
            if id_ok(&id) && !ids.contains(&id) && ids.len() < MAX_ORDERED_FOLDERS {
                ids.push(id);
            }
        }
        if !ids.is_empty() {
            out.push(FolderOrder { account: o.account, ids });
        }
        if out.len() >= MAX_ORDER_ACCOUNTS {
            break;
        }
    }
    out
}

impl crate::General {
    pub fn folder_look(&self, account: &str, folder: &str) -> Option<&FolderLook> {
        self.folder_looks
            .iter()
            .find(|l| l.account == account && l.folder == folder)
    }

    /// Change the look of one folder; back to plain removes the entry.
    pub fn set_folder_look(
        &mut self,
        account: &str,
        folder: &str,
        change: impl FnOnce(&mut FolderLook),
    ) {
        let mut look = self
            .folder_look(account, folder)
            .cloned()
            .unwrap_or_else(|| FolderLook {
                account: account.to_owned(),
                folder: folder.to_owned(),
                ..FolderLook::default()
            });
        change(&mut look);
        self.folder_looks
            .retain(|l| !(l.account == account && l.folder == folder));
        let plain = look.color.is_none() && look.count == FolderCount::Auto;
        if !plain && id_ok(account) && id_ok(folder) && self.folder_looks.len() < MAX_FOLDER_LOOKS
        {
            self.folder_looks.push(look);
        }
    }

    pub fn folder_order_of(&self, account: &str) -> &[String] {
        self.folder_order
            .iter()
            .find(|o| o.account == account)
            .map(|o| o.ids.as_slice())
            .unwrap_or(&[])
    }

    /// Keep this order for the account (the full sibling list, as the pane has it now).
    pub fn set_folder_order(&mut self, account: &str, ids: Vec<String>) {
        self.folder_order.retain(|o| o.account != account);
        if !id_ok(account) {
            return;
        }
        let cleaned = clean_orders(vec![FolderOrder {
            account: account.to_owned(),
            ids,
        }]);
        self.folder_order.extend(cleaned);
    }
}

/// Sort brothers: the ones in `order` first in that order, the rest after as they came.
pub fn sort_by_order<T>(items: &mut [T], order: &[String], id: impl Fn(&T) -> &str) {
    if order.is_empty() {
        return;
    }
    // stable sort, so the server order stays for the ones not in the list
    items.sort_by_key(|t| order.iter().position(|o| o == id(t)).unwrap_or(usize::MAX));
}

/// The brothers with `id` one place up (-1) or down (+1). None when it can not go.
pub fn moved(siblings: &[String], id: &str, up: bool) -> Option<Vec<String>> {
    let i = siblings.iter().position(|s| s == id)?;
    let j = if up { i.checked_sub(1)? } else { i + 1 };
    if j >= siblings.len() {
        return None;
    }
    let mut out = siblings.to_vec();
    out.swap(i, j);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_plain_look_is_not_kept() {
        let mut g = crate::General::default();
        g.set_folder_look("a", "f", |l| l.color = Some(0xFF0000));
        assert_eq!(g.folder_looks.len(), 1);
        g.set_folder_look("a", "f", |l| l.color = None);
        assert!(g.folder_looks.is_empty());
    }

    #[test]
    fn bad_looks_and_orders_are_cleaned() {
        let looks = vec![
            FolderLook { account: "a".into(), folder: "f".into(), color: Some(0xFF12_3456), count: FolderCount::Auto },
            FolderLook { account: "a".into(), folder: "f".into(), color: Some(1), count: FolderCount::Auto },
            FolderLook { account: "".into(), folder: "g".into(), color: Some(1), count: FolderCount::Auto },
            FolderLook { account: "a".into(), folder: "h".into(), color: None, count: FolderCount::Auto },
        ];
        let out = clean_looks(looks);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].color, Some(0x12_3456));
        let orders = vec![
            FolderOrder { account: "a".into(), ids: ids(&["x", "x", "", "y"]) },
            FolderOrder { account: "a".into(), ids: ids(&["z"]) },
        ];
        let out = clean_orders(orders);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].ids, ids(&["x", "y"]));
    }

    #[test]
    fn brothers_follow_the_order_and_the_rest_stays() {
        let mut v = ids(&["a", "b", "c", "d"]);
        sort_by_order(&mut v, &ids(&["c", "a"]), |s| s.as_str());
        assert_eq!(v, ids(&["c", "a", "b", "d"]));
    }

    #[test]
    fn move_up_and_down_stop_at_the_ends() {
        let v = ids(&["a", "b", "c"]);
        assert_eq!(moved(&v, "b", true), Some(ids(&["b", "a", "c"])));
        assert_eq!(moved(&v, "b", false), Some(ids(&["a", "c", "b"])));
        assert_eq!(moved(&v, "a", true), None);
        assert_eq!(moved(&v, "c", false), None);
        assert_eq!(moved(&v, "x", false), None);
    }
}
