// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Local MCP server so coding agents can read allowed folders and propose replies.
//! Off by default, binds 127.0.0.1 only, every request needs the bearer token.

mod auth;
mod pictures;
mod policy;
mod server;
mod tools;

pub use auth::{
    AccessToken, NamedToken, TokenSet, clean_name, load_or_create_token, load_tokens, save_tokens,
};
pub use pictures::{MemPicture, PictureSource};
pub use policy::Policy;
pub use server::{McpHandle, serve};
pub use tools::{Accounts, McpAccount, OutlookTools};
