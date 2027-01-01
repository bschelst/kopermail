// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What a reply or forward does with each file of the original, as plain decisions
//! without any fetching, so they can be tested. A forward takes every file like
//! outlook, what can not go is named with the reason, never left off without a word.

use lang::{tk, trn};
use mail::Attachment;
use mail::attachments::AttachmentInfo;

/// a file over what a mail takes in total never goes along, no use fetching it
pub(crate) const MAX_ORIG_BYTES: u64 = mail::MAX_TOTAL_ATTACHMENT_BYTES as u64;

/// the reason for a file over the limit, also shown to the user
pub(crate) const TOO_BIG: &str = tk!("too big for a mail");
const NO_FILES: &str = tk!("a reply takes no files");
pub(crate) const CAME_EMPTY: &str = tk!("it came empty");
pub(crate) const NO_LIST: &str = tk!("the list could not be fetched");
pub(crate) const ALL_FILES: &str = tk!("the files of the original mail");
/// our own words in a `Missing`, a server error is not in here
const WORDS: [&str; 5] = [TOO_BIG, NO_FILES, CAME_EMPTY, NO_LIST, ALL_FILES];

/// What happens with one file of the original
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Plan {
    /// the bytes are fetched, it goes as file or as picture in the text
    File,
    /// a attached mail or event: fetched as MIME, it goes as .eml
    Item,
    /// a cloud file: it goes as link
    Link(String),
    /// not taken, with the reason
    Skip(&'static str),
}

impl Plan {
    pub(crate) fn fetches(&self) -> bool {
        matches!(self, Plan::File | Plan::Item)
    }
}

/// What a reply or forward does with `a`. A reply takes only the pictures of the text
/// (outlook does the same), a forward everything, also a inline one without cid or one
/// that is no picture: those were dropped before and nobody saw it
pub(crate) fn plan(a: &AttachmentInfo, files_too: bool) -> Plan {
    if !files_too {
        let picture = a.inline && a.content_id.is_some() && !a.is_item && a.link.is_none();
        return match (picture, a.size > MAX_ORIG_BYTES) {
            (true, false) => Plan::File,
            (true, true) => Plan::Skip(TOO_BIG),
            _ => Plan::Skip(NO_FILES),
        };
    }
    if let Some(url) = &a.link {
        return Plan::Link(url.clone());
    }
    if a.size > MAX_ORIG_BYTES {
        return Plan::Skip(TOO_BIG);
    }
    if a.is_item { Plan::Item } else { Plan::File }
}

/// what a reply or forward fetches of `a`
pub(crate) fn wanted(a: &AttachmentInfo, files_too: bool) -> bool {
    plan(a, files_too).fetches()
}

/// The files a forward leaves out on purpose, as (name, why). A reply leaves files
/// out by design, that is no news for the user
pub(crate) fn left_out(list: &[AttachmentInfo], files_too: bool) -> Vec<Missing> {
    if !files_too {
        return Vec::new();
    }
    list.iter()
        .filter_map(|a| match plan(a, true) {
            Plan::Skip(why) => Some(Missing::new(&a.name, why)),
            _ => None,
        })
        .collect()
}

/// One line per file of the original in the log: what it is and what happens with it.
/// Names and sizes only, never content
pub(crate) fn log_plan(who: &str, a: &AttachmentInfo, p: &Plan) {
    let what = match p {
        Plan::File => "goes".to_owned(),
        Plan::Item => "goes as .eml".to_owned(),
        Plan::Link(_) => "goes as link".to_owned(),
        Plan::Skip(why) => format!("dropped: {why}"),
    };
    tracing::info!(
        "{who}: original file {:?} {} bytes inline={} cid={} item={} link={}: {what}",
        a.name,
        a.size,
        a.inline,
        a.content_id.is_some(),
        a.is_item,
        a.link.is_some()
    );
}

/// A file of the original that does not go along, and why
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Missing {
    pub(crate) name: String,
    pub(crate) why: String,
}

impl Missing {
    /// A error text has the file name often in it self ("plan.pdf is a link"), the
    /// label has it in front already: there it is "it", else you read the name twice
    pub(crate) fn new(name: &str, why: &str) -> Self {
        // a very short name ("a") is found in every word, then the text stays
        let why = if name.trim().chars().count() < 4 { why.to_owned() } else { why.replace(name, "it") };
        Missing { name: name.to_owned(), why }
    }

    /// "plan.pdf (too big for a mail)"
    pub(crate) fn label(&self) -> String {
        // the note in the draft keeps the english one, only the screen is translated
        let shown = |t: &str| WORDS.into_iter().find(|w| *w == t).map_or_else(|| t.to_owned(), |w| lang::text(w).to_owned());
        format!("{} ({})", shown(&self.name), shown(&self.why))
    }

    pub(crate) fn note(&self) -> mail::MissingFile {
        mail::MissingFile { name: self.name.clone(), why: self.why.clone() }
    }

    pub(crate) fn from_note(n: &mail::MissingFile) -> Self {
        Missing { name: n.name.clone(), why: n.why.clone() }
    }
}

/// Adds `more` to `list`, a file that is there already (same name) once only. A mail
/// opened again knows them from its note and the fetch finds them a second time
pub(crate) fn merge_missing(list: &mut Vec<Missing>, more: Vec<Missing>) {
    for m in more {
        if !list.iter().any(|k| k.name == m.name) {
            list.push(m);
        }
    }
}

/// The missing files the outbox may not leave out: all of them, except the ones the
/// user said yes to (`ok` with the names of the note of the draft)
pub(crate) fn not_allowed(missing: Vec<Missing>, note: &[mail::MissingFile], ok: bool) -> Vec<Missing> {
    missing
        .into_iter()
        .filter(|m| !(ok && note.iter().any(|n| n.name == m.name)))
        .collect()
}

/// The file as it goes in the new mail. A cid only stays for a real picture that is in
/// the text (`in_text`), else it is a plain file: a inline part that is no picture, or
/// one the text never shows, went lost before. The picture type comes from the bytes,
/// a logo comes often as octet-stream
pub(crate) fn placed(mut a: Attachment, in_text: impl Fn(&str) -> bool) -> Attachment {
    let picture = mail::attachments::image_type(&a.bytes);
    if let Some(ct) = picture.filter(|_| a.inline_id.is_some()) {
        a.content_type = ct.to_owned();
    }
    let keep = picture.is_some() && a.inline_id.as_deref().is_some_and(&in_text);
    if !keep {
        a.inline_id = None;
    }
    a
}

/// The same file twice: same content and the same place (text or file)
pub(crate) fn same_file(a: &Attachment, b: &Attachment) -> bool {
    a.inline_id == b.inline_id && a.bytes.len() == b.bytes.len() && a.content_key() == b.content_key()
}

/// Send must ask first: files of the original are missing and the user did not say
/// yet to send without them
pub(crate) fn must_ask(missing: &[Missing], said_yes: bool) -> bool {
    !missing.is_empty() && !said_yes
}

/// The question above Send: every missing file with its reason
pub(crate) fn ask_text(missing: &[Missing]) -> String {
    let list: Vec<String> = missing.iter().map(Missing::label).collect();
    let n = missing.len();
    let head = trn!(n, "{n} file of the original mail can not go along", "{n} files of the original mail can not go along");
    format!("{head}: {}", list.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn att(name: &str, inline: bool, cid: Option<&str>, size: u64) -> AttachmentInfo {
        AttachmentInfo {
            id: name.into(),
            name: name.into(),
            content_type: "image/png".into(),
            size,
            inline,
            is_item: false,
            content_id: cid.map(str::to_owned),
            link: None,
        }
    }

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0, 0];

    #[test]
    fn a_forward_takes_files_and_pictures_a_reply_only_pictures() {
        let file = att("plan.docx", false, None, 10);
        let pic = att("logo.png", true, Some("logo1"), 10);
        let big = att("huge.zip", false, None, MAX_ORIG_BYTES + 1);
        assert!(wanted(&file, true) && wanted(&pic, true) && !wanted(&big, true));
        assert!(!wanted(&file, false) && wanted(&pic, false));
        let left = left_out(&[file, pic, big], true);
        assert_eq!(left, vec![Missing::new("huge.zip", TOO_BIG)]);
    }

    #[test]
    fn a_forward_takes_inline_ones_without_cid_and_non_pictures() {
        // the old rule dropped these without a word
        let no_cid = att("scan.pdf", true, None, 10);
        let odd = AttachmentInfo { content_type: "application/pdf".into(), ..att("x.pdf", true, Some("c9"), 10) };
        assert_eq!(plan(&no_cid, true), Plan::File);
        assert_eq!(plan(&odd, true), Plan::File);
        assert!(left_out(&[no_cid.clone(), odd], true).is_empty());
        // a reply does not take files, also not these
        assert_eq!(plan(&no_cid, false), Plan::Skip(NO_FILES));
        assert!(left_out(&[no_cid], false).is_empty());
    }

    #[test]
    fn a_attached_mail_goes_as_item_a_link_as_link() {
        let item = AttachmentInfo { is_item: true, content_type: "message/rfc822".into(), ..att("attachment-2", false, None, 193_000) };
        assert_eq!(plan(&item, true), Plan::Item);
        assert!(wanted(&item, true));
        assert!(!wanted(&item, false));
        let big_item = AttachmentInfo { size: MAX_ORIG_BYTES + 1, ..item };
        assert_eq!(plan(&big_item, true), Plan::Skip(TOO_BIG));
        let link = AttachmentInfo { link: Some("https://x.sharepoint.com/a".into()), ..att("a.docx", false, None, 0) };
        assert_eq!(plan(&link, true), Plan::Link("https://x.sharepoint.com/a".into()));
        assert!(!wanted(&link, true));
        assert!(left_out(&[link], true).is_empty());
    }

    fn file(name: &str, cid: Option<&str>, bytes: &[u8]) -> Attachment {
        Attachment {
            name: name.into(),
            content_type: "application/octet-stream".into(),
            bytes: bytes.to_vec(),
            inline_id: cid.map(Into::into),
        }
    }

    #[test]
    fn only_a_picture_in_the_text_keeps_its_cid() {
        let in_text = |c: &str| c == "shown";
        let pic = placed(file("logo", Some("shown"), PNG), in_text);
        assert_eq!(pic.inline_id.as_deref(), Some("shown"));
        assert_eq!(pic.content_type, "image/png");
        // a picture the text does not show: a plain file, not dropped
        let hidden = placed(file("logo2", Some("other"), PNG), in_text);
        assert_eq!(hidden.inline_id, None);
        // a inline part that is no picture: a plain file too
        let pdf = placed(file("x.pdf", Some("shown"), b"%PDF-1"), in_text);
        assert_eq!(pdf.inline_id, None);
        assert_eq!(pdf.content_type, "application/octet-stream");
        let plain = placed(file("a.txt", None, b"hi"), in_text);
        assert_eq!(plain.inline_id, None);
    }

    #[test]
    fn same_name_and_size_is_not_the_same_file() {
        let a = file("scan.pdf", None, b"aaaa");
        assert!(same_file(&a, &file("scan.pdf", None, b"aaaa")));
        assert!(!same_file(&a, &file("scan.pdf", None, b"bbbb")));
        assert!(!same_file(&a, &file("scan.pdf", Some("c"), b"aaaa")));
    }

    #[test]
    fn send_asks_when_a_file_is_missing() {
        let m = vec![Missing::new("a.pdf", TOO_BIG), Missing::new("b.eml", "timeout")];
        assert!(must_ask(&m, false));
        assert!(!must_ask(&m, true));
        assert!(!must_ask(&[], false));
        let t = ask_text(&m);
        assert!(t.starts_with("2 files of the original mail can not go along"));
        assert!(t.contains("a.pdf (too big for a mail)") && t.contains("b.eml (timeout)"));
        assert!(ask_text(&m[..1]).starts_with("1 file "));
    }

    #[test]
    fn the_name_is_not_twice_in_the_label() {
        let m = Missing::new("plan.pdf", "plan.pdf is a link, open it instead");
        assert_eq!(m.label(), "plan.pdf (it is a link, open it instead)");
        assert_eq!(Missing::new("a", "a timeout").why, "a timeout");
    }

    #[test]
    fn a_mail_opened_again_still_knows_what_is_missing() {
        // the note of the draft back in the list, the fetch after it adds no second one
        let note = [Missing::new("big.zip", TOO_BIG).note()];
        let mut list: Vec<Missing> = note.iter().map(Missing::from_note).collect();
        merge_missing(&mut list, vec![Missing::new("big.zip", TOO_BIG), Missing::new("b.eml", "offline")]);
        assert_eq!(list.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["big.zip", "b.eml"]);
        assert!(must_ask(&list, false));
    }

    #[test]
    fn the_outbox_leaves_out_only_what_the_user_said_yes_to() {
        let note = vec![Missing::new("big.zip", TOO_BIG).note()];
        let found = || vec![Missing::new("big.zip", TOO_BIG), Missing::new("new.pdf", "timeout")];
        // no yes: both stop the send
        assert_eq!(not_allowed(found(), &note, false).len(), 2);
        // yes to big.zip: a new failure still stops it
        let left = not_allowed(found(), &note, true);
        assert_eq!(left, vec![Missing::new("new.pdf", "timeout")]);
        assert!(not_allowed(vec![Missing::new("big.zip", TOO_BIG)], &note, true).is_empty());
    }
}
