// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Outlook data files (.pst) for the app: open one read only (folders, mails, attachments,
//! search), turn its mails into mime for a copy into an account, and write a new .pst from
//! the mime of mails. The file format itself is the `pst` crate.

mod export;
mod contact;
mod ids;
mod message;
mod props;
mod read;
mod rtf;
mod to_mime;

use std::sync::atomic::{AtomicBool, Ordering};

pub use export::{ExportMail, ExportProgress, PstWriter};
pub use ids::{FOLDER_PREFIX, PstId, folder_id, message_id, parse_id};
pub use message::{OpenedMail, PstAttachment, attachment_bytes, open_mail};
pub use read::{PstFolderInfo, PstInfo, folders, list_messages, open_info, search};
pub use to_mime::{MimeMail, folder_mail_nids, mail_as_mime};

/// The most one value (a body, an attachment, the rows of a table) may be when read. A
/// damaged or hostile file can not make us allocate more than this for one thing.
pub const MAX_VALUE: u64 = 128 * 1024 * 1024;
/// folders read from one file at most, and how deep
pub const MAX_FOLDERS: usize = 20_000;
pub const MAX_DEPTH: usize = 2048;
/// rows of one folder shown in the list at most (newest first)
pub const MAX_LIST: usize = 20_000;

/// A cancel switch shared with a running job, checked between mails.
#[derive(Debug, Default)]
pub struct Cancel(AtomicBool);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> anyhow::Result<()> {
        if self.is_cancelled() {
            anyhow::bail!("cancelled");
        }
        Ok(())
    }
}

/// True when the error is the cancel of the user, not a real failure.
pub fn is_cancelled(e: &anyhow::Error) -> bool {
    e.to_string() == "cancelled"
}
