// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Template variables like The Bat! has them, written {{KM_Name}} (case does not
//! matter): {{KM_Date}}, {{KM_OFromName}}, {{KM_DateFormat="dd-MM-yyyy"}},
//! {{KM_If:"{{KM_ToFName}}":"Hello {{KM_ToFName}},":"Hello,"}}... They are filled in
//! when a template is used. An unknown one stays as it is (also a {{...}} without
//! KM_), a known one without a value gives nothing (never "None"). \{{ stays {{.

mod catalog;
pub(crate) mod assist;
pub(crate) mod ctx;
mod engine;
mod scan;
pub(crate) mod picker;
mod text;
pub(crate) mod ui;

#[cfg(test)]
mod tests;

pub use scan::{typed_token, var_len};
pub use text::{escape, strip_subject};

use chrono::NaiveDateTime;

/// where {{KM_Cursor}} puts the cursor, taken out again after the insert
pub const CURSOR: char = '\u{E000}';
/// {{KM_Template}} inside a template inside a template, no deeper
pub const MAX_DEPTH: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Nl,
}

/// The output is html (a mail body) or plain text (the subject).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plain,
    Html,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    High,
    Normal,
    Low,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub addr: String,
}

/// The mail that is answered or forwarded.
#[derive(Debug, Clone, Default)]
pub struct Orig {
    pub from: Person,
    pub subject: String,
    pub received: Option<NaiveDateTime>,
    /// the whole text, plain
    pub text: String,
    pub attach_names: Vec<String>,
    pub size: u64,
}

/// Me, from the profile of the account. Empty what is not known.
#[derive(Debug, Clone, Default)]
pub struct Me {
    pub name: String,
    pub addr: String,
    pub title: String,
    pub company: String,
    pub phone: String,
}

/// Reads a text file for {{KM_Cookie="path"}}, None when it may not or can not.
pub type FileReader = Box<dyn Fn(&str) -> Option<String>>;

/// Everything the variables can be filled with.
pub struct Ctx {
    /// local time now
    pub now: NaiveDateTime,
    /// regional settings: 12 hour clock, how a date is written
    pub h12: bool,
    pub date_style: settings::DateStyle,
    /// the language of the template, for {{KM_Greeting}} and day names
    pub lang: Lang,
    pub orig: Option<Orig>,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    /// the subject the mail has now
    pub subject: String,
    pub me: Me,
    /// the address book: (address lowercase, first name, last name)
    pub book: Vec<(String, String, String)>,
    pub clipboard: String,
    /// the signature of the account, html
    pub signature: String,
    /// (name, body html) of every signature, for {{KM_Signature:"name"}}
    pub signatures: Vec<(String, String)>,
    /// (name, body html) of the other templates, for {{KM_Template}}
    pub templates: Vec<(String, String)>,
    pub account: String,
    /// the user's own quotes for {{KM_Cookie}}, one per line
    pub cookies: String,
    pub read_file: Option<FileReader>,
    /// picks the cookie line
    pub seed: u64,
}

impl Default for Ctx {
    fn default() -> Self {
        Self {
            now: chrono::DateTime::UNIX_EPOCH.naive_utc(),
            h12: false,
            date_style: settings::DateStyle::Names,
            lang: Lang::En,
            orig: None,
            to: Vec::new(),
            cc: Vec::new(),
            subject: String::new(),
            me: Me::default(),
            book: Vec::new(),
            clipboard: String::new(),
            signature: String::new(),
            signatures: Vec::new(),
            templates: Vec::new(),
            account: String::new(),
            cookies: String::new(),
            read_file: None,
            seed: 0,
        }
    }
}

/// What came out: the text, whether the cursor mark is in it, and an importance
/// asked by {{KM_Priority}}.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expanded {
    pub text: String,
    pub cursor: bool,
    pub priority: Option<Priority>,
}

/// Fill in every variable of `src`.
pub fn expand(src: &str, ctx: &Ctx, mode: Mode) -> Expanded {
    let mut e = engine::Engine::new(ctx, mode);
    e.run(src, 0);
    e.finish()
}

/// Does the text have a variable at all (a cheap check before the work)?
pub fn has_vars(src: &str) -> bool {
    src.to_ascii_lowercase().contains("{{km_")
}
