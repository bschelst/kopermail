// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Previews of attachments inside the app: PDF pages drawn by a pure rust renderer in
//! a worker process of their own, and plain text files. Everything has a limit (size,
//! pages, pixels, time, and memory and cpu of the worker), so a hostile file can not
//! hang the app or eat all memory.

mod child;
pub mod limits;
pub mod office;
mod proto;
mod render;
pub mod sample;
pub mod text;
mod worker;

pub use child::{WORKER_ARG, run_worker};
pub use limits::Failure;
pub use worker::{Bitmap, DocInfo, Worker, worker_command};

/// What kind of preview a file gets, by name first, else by content type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Text,
    /// a word or odt document, shown as its text
    Document,
}

pub fn kind_of(name: &str, content_type: &str) -> Option<Kind> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("pdf") => return Some(Kind::Pdf),
        Some(e) if text::is_text_ext(e) => return Some(Kind::Text),
        Some(e) if office::is_document_ext(e) => return Some(Kind::Document),
        Some(_) | None => {}
    }
    let ct = content_type.to_ascii_lowercase();
    if ct.starts_with("application/pdf") {
        Some(Kind::Pdf)
    } else if ct.starts_with("text/plain") || ct.starts_with("text/csv") {
        Some(Kind::Text)
    } else if office::is_document_type(&ct) {
        Some(Kind::Document)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_name_then_type() {
        assert_eq!(kind_of("Report.PDF", ""), Some(Kind::Pdf));
        assert_eq!(kind_of("AD0504 - Modify.docx", ""), Some(Kind::Document));
        assert_eq!(kind_of("notes.odt", ""), Some(Kind::Document));
        assert_eq!(kind_of("x", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"), Some(Kind::Document));
        assert_eq!(kind_of("sheet.xlsx", ""), None);
        assert_eq!(kind_of("build.log", ""), Some(Kind::Text));
        assert_eq!(kind_of("data.csv", ""), Some(Kind::Text));
        assert_eq!(kind_of("noname", "application/pdf"), Some(Kind::Pdf));
        assert_eq!(kind_of("noname", "text/plain; charset=utf-8"), Some(Kind::Text));
        assert_eq!(kind_of("photo.png", "image/png"), None);
        assert_eq!(kind_of("setup.exe", "text/plain"), Some(Kind::Text));
        assert_eq!(kind_of("page.html", "text/html"), None);
    }
}
