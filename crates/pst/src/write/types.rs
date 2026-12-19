// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What a caller hands the writer: messages with recipients and attachments.

use crate::ltp::PropertyValue;
use crate::ndb::Crypt;

/// Settings for a new file.
#[derive(Debug, Clone, Default)]
pub struct WriterOptions {
    /// the name of the store, shown as the top of the folder list
    pub display_name: String,
    /// how data blocks get encoded; Outlook reads all three
    pub crypt: Crypt,
}

/// To, Cc or Bcc (PidTagRecipientType 1, 2, 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecipientKind {
    #[default]
    To,
    Cc,
    Bcc,
}

impl RecipientKind {
    pub(crate) fn value(self) -> i32 {
        match self {
            RecipientKind::To => 1,
            RecipientKind::Cc => 2,
            RecipientKind::Bcc => 3,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct NewRecipient {
    pub name: String,
    pub email: String,
    pub kind: RecipientKind,
    /// more properties for the row of this recipient
    pub properties: Vec<(u16, PropertyValue)>,
}

#[derive(Debug, Clone)]
pub enum AttachmentContent {
    Bytes(Vec<u8>),
    /// an attached mail, written as an embedded message
    Message(Box<NewMessage>),
}

impl Default for AttachmentContent {
    fn default() -> Self {
        AttachmentContent::Bytes(Vec::new())
    }
}

#[derive(Debug, Clone, Default)]
pub struct NewAttachment {
    pub filename: String,
    pub mime_type: String,
    pub content_id: Option<String>,
    pub content: AttachmentContent,
    /// more properties for the attachment object, they win over the ones made here
    pub properties: Vec<(u16, PropertyValue)>,
}

#[derive(Debug, Clone, Default)]
pub struct NewMessage {
    /// PidTagMessageClass, empty gives "IPM.Note"
    pub class: String,
    pub subject: String,
    pub sender_name: String,
    pub sender_email: String,
    /// plain text body
    pub body: String,
    pub html: Option<String>,
    /// the Message-ID header, with its angle brackets
    pub message_id: String,
    /// FILETIME (100 ns since 1601); 0 when not known
    pub delivery_time: i64,
    /// PidTagMessageFlags; the has-attachments bit is set by the writer
    pub flags: i32,
    pub recipients: Vec<NewRecipient>,
    pub attachments: Vec<NewAttachment>,
    /// more properties, they win over the ones made from the fields above
    pub properties: Vec<(u16, PropertyValue)>,
}
