// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The document behind the mail editor: blocks (paragraph, heading, list item, quote)
//! made of runs of styled text, the edit operations on it, and html in and out.
//! No ui code here, so all of it is tested on its own and works the same on every os.

mod html_in;
mod html_out;
mod imagefx;
mod model;
mod table;

pub use html_in::{from_html, from_html_with, link_texts, web_pictures};
pub use html_out::{to_html, to_html_with};
pub use imagefx::{Border, DEFAULT_BORDER_COLOR, ImageFx, MIN_SCALE, SCALES};
pub use model::{Align, Block, Doc, IMAGE_CHAR, Kind, MAX_INDENT, Pos, Run, Style, order};
pub use table::{Cell, MAX_COLS, MAX_ROWS};
