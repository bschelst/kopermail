// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mail through the Outlook REST api (/api/beta) the web app uses itself.

mod actions;
mod api;
pub mod archive;
pub mod attachments;
pub mod calendar;
mod compose;
pub mod contacts;
pub mod extras;
pub mod folders;
pub mod kql;
pub mod link;
mod link_lines;
#[cfg(windows)]
mod link_win;
pub mod local_rules;
pub mod format;
pub mod mailbox;
pub mod mailtips;
pub mod mbox;
pub mod mbox_paths;
pub mod merge;
mod mime_out;
pub mod offline;
pub mod onedrive;
pub mod org;
pub mod folder_rights;
mod owa;
mod owa_calls;
mod parse;
pub mod people;
pub mod protected;
pub mod presence;
pub mod reactions;
mod reactions_blob;
pub mod quotes;
pub mod receipt;
pub mod recurrence;
pub mod sanitize;
pub mod search_folders;
mod sent_check;
pub mod size;
mod sync;
#[cfg(test)]
mod testkit;
pub mod todo;
pub mod transfer;
pub mod trackers;
pub mod unsubscribe;
pub mod upload_progress;

pub use actions::is_internal_alias;
pub use actions::{
    FlagState, MoveTarget, always_focus, delete, delete_found_nothing, fetch_body, me, move_to, my_photo, owa_mail_gone, set_categories,
    set_flag, set_focused, set_read, user_photo,
};
pub use api::MailApi;
pub use compose::{
    MAX_BODY_BYTES, MAX_SUBJECT_CHARS,
    Attachment, ComposeKind, CopyKind, Draft, DraftRef, Importance, ItemCopies, LinkAttachment, LocalFile, MAX_ATTACHMENT_BYTES, MissingFile, OriginalFiles,
    MAX_TOTAL_ATTACHMENT_BYTES, PgpMode, Sensitivity, SmimeMode, UploadedAttachment, bare_address, create,
    can_leave_server, let_go_of_server, discard, discard_all, discard_for_good, draft_fields, img_cid, load_draft, only_on_server, pairs, text_has_cid, reply_recipients, save, send, send_draft, send_mime,
    split_addresses, update,
};
pub use parse::{parse_body, parse_folders, parse_messages};
pub use size::{MailboxSize, folder_sizes, mailbox_size, microsoft_quota};
pub use sent_check::{OUTBOX_MARK_PROP, SentCheck, find_sent, valid_mark};
pub use sync::{
    SentReactionCount, SyncLimits, SyncReport, fetch_older, fetch_older_days, fetch_oldest, older_days, sync,
};
