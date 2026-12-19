// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing a new Unicode .pst file. Messages go to disk as they come in; folders,
//! tables, the store, the b-trees, the maps and the header are written at `finish`.
//! A file that is not finished is not valid (its header is missing).

mod blocks;
mod btree;
mod bth;
mod ctx;
mod folders;
mod heap;
mod maps;
mod message;
mod pc;
mod schema;
mod space;
mod tc;
mod types;
#[cfg(test)]
mod tests;

use std::fs::OpenOptions;
use std::path::Path;

pub use types::{AttachmentContent, NewAttachment, NewMessage, NewRecipient, RecipientKind, WriterOptions};

use blocks::Blocks;
use btree::PageIds;
use ctx::{Ctx, NodeOut};
use folders::{DELETED_ITEMS, Folders, IPM_SUBTREE, SEARCH_ROOT};
use schema::*;
use space::Space;

use crate::error::{Error, Result};
use crate::ltp::PropertyValue;
use crate::ndb::header::{Header, Root};
use crate::ndb::{Format, nid};

/// VALID_AMAP2 ([MS-PST] 2.2.2.5)
const AMAP_VALID: u8 = 2;
/// PidTagValidFolderMask: subtree, wastebasket and finder are there
const FOLDER_MASK: i32 = 0x89;
/// PidTagNameidBucketCount of a new map ([MS-PST] 2.4.7.5)
const BUCKETS: i32 = 251;

pub struct Writer {
    ctx: Ctx,
    folders: Folders,
    display_name: String,
    uid: [u8; 16],
    crypt: crate::ndb::Crypt,
}

impl Writer {
    /// A new file at `path`. A file that is there already is an error (no overwrite,
    /// no race between a check and the create). On unix only the owner may read it.
    pub fn create(path: impl AsRef<Path>, options: &WriterOptions) -> Result<Writer> {
        let mut open = OpenOptions::new();
        open.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
        let file = open.open(path.as_ref())?;
        let blocks = Blocks::new(Space::new(file), options.crypt);
        let mut ctx = Ctx::new(blocks);
        for id in [IPM_SUBTREE, SEARCH_ROOT, DELETED_ITEMS] {
            ctx.mark_used(id);
        }
        Ok(Writer {
            ctx,
            folders: Folders::minimal(),
            display_name: options.display_name.chars().filter(|c| !c.is_control()).take(255).collect(),
            uid: *uuid::Uuid::new_v4().as_bytes(),
            crypt: options.crypt,
        })
    }

    /// "Top of Personal Folders", where the folders of the user go.
    pub fn ipm_subtree(&self) -> u32 {
        IPM_SUBTREE
    }

    pub fn deleted_items(&self) -> u32 {
        DELETED_ITEMS
    }

    /// A subfolder of `parent` by its name.
    pub fn find_folder(&self, parent: u32, name: &str) -> Option<u32> {
        self.folders.find(parent, name)
    }

    /// A new folder under `parent`; `class` is the container class ("IPF.Note" for mail).
    pub fn create_folder(&mut self, parent: u32, name: &str, class: &str) -> Result<u32> {
        self.folders.add(&mut self.ctx, parent, name, class)
    }

    /// The folder at this path from the top, made where it is missing.
    pub fn folder_path(&mut self, names: &[&str], class: &str) -> Result<u32> {
        let mut at = IPM_SUBTREE;
        for n in names {
            at = match self.find_folder(at, n) {
                Some(f) => f,
                None => self.create_folder(at, n, class)?,
            };
        }
        Ok(at)
    }

    /// Writes one message into `folder`; gives its node id. When it fails nothing of
    /// the message is in the file (only the room its blocks took).
    pub fn add_message(&mut self, folder: u32, m: NewMessage) -> Result<u32> {
        self.folders.user_folder(folder)?;
        let blocks_before = self.ctx.blocks.entries.len();
        let counters_before = self.ctx.counters;
        let result = message::write(&mut self.ctx, m, 0);
        let (out, props) = match result {
            Ok(r) => r,
            Err(e) => {
                self.ctx.blocks.entries.truncate(blocks_before);
                self.ctx.counters = counters_before;
                return Err(e);
            }
        };
        let id = self.ctx.new_nid(nid::TYPE_NORMAL_MESSAGE)?;
        self.ctx.add_node(id, out, folder);
        let unread = props.iter().rev().find(|p| p.0 == MESSAGE_FLAGS).and_then(|p| p.1.as_i32()).is_none_or(|f| f & MSGFLAG_READ == 0);
        let f = self.folders.map.get_mut(&folder).ok_or(Error::NotFound("folder"))?;
        f.rows.push(folders::contents_row(id, &props));
        f.count += 1;
        f.unread += u32::from(unread);
        Ok(id)
    }

    fn entry_id(&self, id: u32) -> PropertyValue {
        let mut b = vec![0u8; 4];
        b.extend_from_slice(&self.uid);
        b.extend_from_slice(&id.to_le_bytes());
        PropertyValue::Binary(b)
    }

    fn write_store(&mut self) -> Result<()> {
        let props = vec![
            (RECORD_KEY, PropertyValue::Binary(self.uid.to_vec())),
            (DISPLAY_NAME, PropertyValue::String(self.display_name.clone())),
            (IPM_SUBTREE_ENTRY_ID, self.entry_id(IPM_SUBTREE)),
            (WASTEBASKET_ENTRY_ID, self.entry_id(DELETED_ITEMS)),
            (FINDER_ENTRY_ID, self.entry_id(SEARCH_ROOT)),
            (VALID_FOLDER_MASK, PropertyValue::Integer32(FOLDER_MASK)),
            (PST_PASSWORD, PropertyValue::Integer32(0)),
        ];
        let out = pc::write(&mut self.ctx, &props, Vec::new())?;
        self.ctx.add_node(nid::MESSAGE_STORE, out, 0);
        let names = vec![
            (NAMEID_BUCKET_COUNT, PropertyValue::Integer32(BUCKETS)),
            (0x0002, PropertyValue::Binary(Vec::new())),
            (0x0003, PropertyValue::Binary(Vec::new())),
            (0x0004, PropertyValue::Binary(Vec::new())),
        ];
        let out = pc::write(&mut self.ctx, &names, Vec::new())?;
        self.ctx.add_node(nid::NAME_TO_ID_MAP, out, 0);
        Ok(())
    }

    /// The empty template tables and the empty search queues ([MS-PST] 2.7.1).
    fn write_fixed_nodes(&mut self) -> Result<()> {
        let templates: [(u32, &[u32]); 6] = [
            (nid::HIERARCHY_TABLE_TEMPLATE, HIERARCHY_COLUMNS),
            (nid::CONTENTS_TABLE_TEMPLATE, CONTENTS_COLUMNS),
            (nid::ASSOC_CONTENTS_TABLE_TEMPLATE, ASSOC_COLUMNS),
            (nid::SEARCH_CONTENTS_TABLE_TEMPLATE, SEARCH_CONTENTS_COLUMNS),
            (nid::RECIPIENT_TABLE, RECIPIENT_COLUMNS),
            (nid::ATTACHMENT_TABLE, ATTACHMENT_COLUMNS),
        ];
        for (id, cols) in templates {
            let out = tc::write(&mut self.ctx, cols, &[])?;
            self.ctx.add_node(id, out, 0);
        }
        // an empty queue still needs a data block, one of 0 bytes (2.7.3.5, 2.4.8.3)
        for id in [nid::SEARCH_MANAGEMENT_QUEUE, nid::SEARCH_ACTIVITY_LIST] {
            let bid_data = self.ctx.blocks.block(&[], false)?;
            self.ctx.add_node(id, NodeOut { bid_data, bid_sub: 0 }, 0);
        }
        Ok(())
    }

    /// Writes everything that is left and the header. Only now the file is valid.
    pub fn finish(mut self) -> Result<()> {
        self.folders.write(&mut self.ctx)?;
        self.write_store()?;
        self.write_fixed_nodes()?;
        let Ctx { blocks, counters, mut nodes } = self.ctx;
        let bid_next_b = blocks.next_bid();
        let mut entries = blocks.entries;
        let mut space = blocks.space;
        let mut pages = PageIds { next: 1 };
        let nbt = btree::write_nbt(&mut space, &mut pages, &mut nodes)?;
        let bbt = btree::write_bbt(&mut space, &mut pages, &mut entries)?;
        let eof = space.close_sections()?;
        let maps = maps::write(&mut space, &mut pages.next)?;
        let header = Header {
            format: Format::Unicode,
            crypt: self.crypt,
            bid_next_b,
            bid_next_p: pages.next,
            unique: nodes.len() as u32,
            rgnid: counters,
            root: Root { file_eof: eof, amap_last: maps.amap_last, amap_free: maps.amap_free, pmap_free: 0, nbt, bbt, amap_valid: AMAP_VALID },
        };
        space.write_now(0, &header.to_unicode_bytes()?)?;
        space.finish(eof)
    }
}
