// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! CalDAV and CardDAV: find the calendars and address books of a server, keep a local
//! copy in sync (sync-collection when the server can, else ctag and etags) and write
//! events and contacts back with If-Match so a change on the server is never overwritten.
//!
//! No ui and no storage here: the app keeps the `sync::CollState` where it wants.

pub mod client;
pub mod discover;
pub mod ical;
pub mod ical_write;
pub mod link;
pub mod sync;
pub mod text;
pub mod vcard;
pub mod xml;

pub use client::{DavClient, Login};
pub use discover::{Collection, Found, Kind, Start};
pub use sync::{CollState, Item, SyncReport};

/// one answer of the server, a big address book in one multiget batch stays far below
pub const MAX_BODY: usize = 32 * 1024 * 1024;
/// one event or contact, a vcard with a photo is the biggest we expect
pub const MAX_ITEM: usize = 2 * 1024 * 1024;
/// objects per collection, more is not a calendar but a mistake (or an attack)
pub const MAX_ITEMS: usize = 20_000;
/// collections per home
pub const MAX_COLLECTIONS: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum DavError {
    #[error("the address can not be used: {0}")]
    BadUrl(String),
    #[error("the server did not take the user name or password")]
    Auth,
    #[error("it was changed on the server in the mean time")]
    Conflict,
    #[error("not found on the server")]
    NotFound,
    #[error("the server answered {0}")]
    Status(u16),
    #[error("no connection: {0}")]
    Net(String),
    #[error("the answer of the server is not usable: {0}")]
    Invalid(String),
    #[error("the answer of the server is too big")]
    TooBig,
    #[error("what should be sent to the server is too big (over 16 MB)")]
    SendTooBig,
    #[error("no calendar or address book found there")]
    NothingFound,
}

pub type Result<T> = std::result::Result<T, DavError>;
