// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The folders of the new file. They stay in memory while messages come in and get
//! written at the end: a PC and three tables each ([MS-PST] 2.4.4, 2.7.3.4).

use std::collections::BTreeMap;

use super::ctx::Ctx;
use super::schema::*;
use super::tc::TcRow;
use super::{pc, tc};
use crate::error::{Error, Result};
use crate::ltp::PropertyValue;
use crate::ltp::prop_type::tag;
use crate::ndb::nid;

/// the fixed folders of a minimal file ([MS-PST] 2.7.1)
pub(crate) const IPM_SUBTREE: u32 = 0x8022;
pub(crate) const SEARCH_ROOT: u32 = 0x8042;
pub(crate) const DELETED_ITEMS: u32 = 0x8062;
pub(crate) const SPAM_SEARCH: u32 = 0x2223;
/// a folder name is at most this many chars
const MAX_NAME: usize = 255;

pub(crate) struct Folder {
    pub(crate) parent: u32,
    pub(crate) name: String,
    pub(crate) class: String,
    pub(crate) children: Vec<u32>,
    /// rows of the contents table, one per message
    pub(crate) rows: Vec<TcRow>,
    /// messages and unread ones, kept apart as the rows go away while writing
    pub(crate) count: u32,
    pub(crate) unread: u32,
}

pub(crate) struct Folders {
    pub(crate) map: BTreeMap<u32, Folder>,
}

fn folder(parent: u32, name: &str, class: &str) -> Folder {
    Folder { parent, name: name.into(), class: class.into(), children: Vec::new(), rows: Vec::new(), count: 0, unread: 0 }
}

impl Folders {
    /// Root, IPM subtree, search root, spam search folder and deleted items.
    pub(crate) fn minimal() -> Folders {
        let mut map = BTreeMap::new();
        let mut root = folder(nid::ROOT_FOLDER, "", "");
        root.children = vec![IPM_SUBTREE, SEARCH_ROOT, SPAM_SEARCH];
        map.insert(nid::ROOT_FOLDER, root);
        let mut ipm = folder(nid::ROOT_FOLDER, "Top of Personal Folders", "");
        ipm.children.push(DELETED_ITEMS);
        map.insert(IPM_SUBTREE, ipm);
        map.insert(SEARCH_ROOT, folder(nid::ROOT_FOLDER, "Search Root", ""));
        map.insert(SPAM_SEARCH, folder(nid::ROOT_FOLDER, "SPAM Search Folder 2", ""));
        map.insert(DELETED_ITEMS, folder(IPM_SUBTREE, "Deleted Items", "IPF.Note"));
        Folders { map }
    }

    pub(crate) fn find(&self, parent: u32, name: &str) -> Option<u32> {
        let p = self.map.get(&parent)?;
        p.children.iter().copied().find(|c| self.map.get(c).is_some_and(|f| f.name == name))
    }

    /// A folder that takes subfolders and mails from the user (not root or search).
    pub(crate) fn user_folder(&self, id: u32) -> Result<&Folder> {
        if matches!(id, nid::ROOT_FOLDER | SEARCH_ROOT | SPAM_SEARCH) {
            return Err(Error::Invalid("not a folder for mails"));
        }
        self.map.get(&id).ok_or(Error::NotFound("folder"))
    }

    pub(crate) fn add(&mut self, ctx: &mut Ctx, parent: u32, name: &str, class: &str) -> Result<u32> {
        self.user_folder(parent)?;
        if name.trim().is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(Error::Invalid("folder name"));
        }
        if self.find(parent, name).is_some() {
            return Err(Error::Invalid("a folder with this name is there already"));
        }
        let id = ctx.new_nid(nid::TYPE_NORMAL_FOLDER)?;
        self.map.insert(id, folder(parent, name, class));
        if let Some(p) = self.map.get_mut(&parent) {
            p.children.push(id);
        }
        Ok(id)
    }

    fn summary(&self, id: u32) -> Vec<(u16, PropertyValue)> {
        let f = &self.map[&id];
        let mut p = vec![
            (DISPLAY_NAME, PropertyValue::String(f.name.clone())),
            (CONTENT_COUNT, PropertyValue::Integer32(f.count as i32)),
            (CONTENT_UNREAD, PropertyValue::Integer32(f.unread as i32)),
            (SUBFOLDERS, PropertyValue::Boolean(!f.children.is_empty())),
        ];
        if !f.class.is_empty() {
            p.push((CONTAINER_CLASS, PropertyValue::String(f.class.clone())));
        }
        p
    }

    /// Writes every folder: its PC and, but for the spam search folder, its tables.
    pub(crate) fn write(&mut self, ctx: &mut Ctx) -> Result<()> {
        let ids: Vec<u32> = self.map.keys().copied().collect();
        for id in ids {
            let props = self.summary(id);
            let out = pc::write(ctx, &props, Vec::new())?;
            ctx.add_node(id, out, self.map[&id].parent);
            if id == SPAM_SEARCH {
                continue;
            }
            let children: Vec<TcRow> = self.map[&id]
                .children
                .iter()
                .map(|c| TcRow { id: *c, cells: self.summary(*c).into_iter().map(|(k, v)| (tag(k, v.prop_type()), v)).collect() })
                .collect();
            let out = tc::write(ctx, HIERARCHY_COLUMNS, &children)?;
            ctx.add_node(nid::with_kind(id, nid::TYPE_HIERARCHY_TABLE), out, 0);
            let rows = std::mem::take(&mut self.map.get_mut(&id).ok_or(Error::NotFound("folder"))?.rows);
            let out = tc::write(ctx, CONTENTS_COLUMNS, &rows)?;
            ctx.add_node(nid::with_kind(id, nid::TYPE_CONTENTS_TABLE), out, 0);
            let out = tc::write(ctx, ASSOC_COLUMNS, &[])?;
            ctx.add_node(nid::with_kind(id, nid::TYPE_ASSOC_CONTENTS_TABLE), out, 0);
        }
        Ok(())
    }
}

/// The row of a message in the contents table, from its properties.
pub(crate) fn contents_row(id: u32, props: &[(u16, PropertyValue)]) -> TcRow {
    let cells = CONTENTS_COLUMNS
        .iter()
        .filter_map(|t| {
            let pid = (t >> 16) as u16;
            props.iter().rev().find(|(k, v)| *k == pid && v.prop_type() == *t as u16).map(|(_, v)| (*t, v.clone()))
        })
        .collect();
    TcRow { id, cells }
}
