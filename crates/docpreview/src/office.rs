// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Word (.docx) and OpenDocument (.odt) files for the preview: only the text, in
//! paragraphs, tables as tab separated rows. No layout, no pictures.
//! A docx is a zip with xml in it, so everything has a limit: the zip, the number of
//! files in it, the unpacked xml (a zip bomb stops at the limit) and the text.

use std::io::{Cursor, Read};

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::Failure;
use crate::text::{MAX_TEXT_BYTES, TextPreview};

/// a document with more files in it than this is no normal document
const MAX_ENTRIES: usize = 10_000;
/// at most this much of the unpacked document xml is read
const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;
/// `<text:s text:c="..."/>`: more spaces then this in one go are cut
const MAX_SPACES: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Flavour {
    Word,
    Odf,
}

pub fn is_document_ext(ext: &str) -> bool {
    matches!(ext, "docx" | "docm" | "dotx" | "odt")
}

pub fn is_document_type(ct: &str) -> bool {
    ct.starts_with("application/vnd.openxmlformats-officedocument.wordprocessingml")
        || ct.starts_with("application/vnd.oasis.opendocument.text")
}

/// The text of a docx or odt, cut at the same limits as a text file.
pub fn preview(bytes: &[u8]) -> Result<TextPreview, Failure> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Failure::NotDocument)?;
    if zip.len() > MAX_ENTRIES {
        return Err(Failure::NotDocument);
    }
    // a docx has word/document.xml, an odt content.xml
    let (name, flavour) = if zip.index_for_name("word/document.xml").is_some() {
        ("word/document.xml", Flavour::Word)
    } else if zip.index_for_name("content.xml").is_some() {
        ("content.xml", Flavour::Odf)
    } else {
        return Err(Failure::NotDocument);
    };
    let file = zip.by_name(name).map_err(|_| Failure::NotDocument)?;
    let mut xml = Vec::new();
    file.take(MAX_XML_BYTES)
        .read_to_end(&mut xml)
        .map_err(|_| Failure::NotDocument)?;
    let (text, cut) = text_of(&xml, flavour)?;
    let mut p = crate::text::preview(text.as_bytes())?;
    p.cut |= cut;
    Ok(p)
}

/// what a tag does with the text, by its name without prefix
fn on_tag(local: &[u8], f: Flavour, out: &mut String, spaces: Option<usize>) {
    match (f, local) {
        (Flavour::Word, b"tab") | (Flavour::Odf, b"tab") => out.push('\t'),
        (Flavour::Word, b"br" | b"cr") | (Flavour::Odf, b"line-break") => out.push('\n'),
        (Flavour::Odf, b"s") => {
            let n = spaces.unwrap_or(1).clamp(1, MAX_SPACES);
            out.extend(std::iter::repeat_n(' ', n));
        }
        _ => {}
    }
}

fn is_para(local: &[u8], f: Flavour) -> bool {
    match f {
        Flavour::Word => local == b"p",
        Flavour::Odf => local == b"p" || local == b"h",
    }
}

fn is_cell(local: &[u8], f: Flavour) -> bool {
    match f {
        Flavour::Word => local == b"tc",
        Flavour::Odf => local == b"table-cell",
    }
}

fn is_row(local: &[u8], f: Flavour) -> bool {
    match f {
        Flavour::Word => local == b"tr",
        Flavour::Odf => local == b"table-row",
    }
}

/// the c="3" of a <text:s>, how many spaces
fn space_count(e: &quick_xml::events::BytesStart<'_>) -> Option<usize> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == b"c")
        .and_then(|a| std::str::from_utf8(&a.value).ok()?.trim().parse().ok())
}

fn entity(name: &[u8]) -> Option<char> {
    Some(match name {
        b"amp" => '&',
        b"lt" => '<',
        b"gt" => '>',
        b"quot" => '"',
        b"apos" => '\'',
        _ => return None,
    })
}

/// Walk the xml: text only where the format keeps it (w:t in word, inside a paragraph
/// in odf), a new line after a paragraph, a tab between table cells.
fn text_of(xml: &[u8], f: Flavour) -> Result<(String, bool), Failure> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut out = String::new();
    // inside a w:t (word) or a paragraph (odf): the text there counts
    let mut in_text = 0usize;
    // inside a table cell: a paragraph end is a space, not a new line
    let mut cell = 0usize;
    loop {
        if out.len() > MAX_TEXT_BYTES {
            return Ok((out, true));
        }
        let ev = reader.read_event_into(&mut buf).map_err(|_| Failure::NotDocument)?;
        match ev {
            // no DOCTYPE in a document, its entities are a known trick
            Event::DocType(_) => return Err(Failure::NotDocument),
            Event::Start(e) => {
                let local = e.local_name();
                let local = local.as_ref();
                let starts_text = match f {
                    Flavour::Word => local == b"t",
                    Flavour::Odf => is_para(local, f),
                };
                if starts_text {
                    in_text += 1;
                }
                if is_cell(local, f) {
                    cell += 1;
                }
                on_tag(local, f, &mut out, None);
            }
            Event::Empty(e) => {
                let local = e.local_name();
                let c = if f == Flavour::Odf && local.as_ref() == b"s" { space_count(&e) } else { None };
                on_tag(local.as_ref(), f, &mut out, c);
                // an empty paragraph is a empty line
                if is_para(local.as_ref(), f) {
                    out.push(if cell > 0 { ' ' } else { '\n' });
                }
            }
            Event::End(e) => {
                let local = e.local_name();
                let local = local.as_ref();
                let ends_text = match f {
                    Flavour::Word => local == b"t",
                    Flavour::Odf => is_para(local, f),
                };
                if ends_text {
                    in_text = in_text.saturating_sub(1);
                }
                if is_para(local, f) {
                    out.push(if cell > 0 { ' ' } else { '\n' });
                } else if is_cell(local, f) {
                    cell = cell.saturating_sub(1);
                    out.push('\t');
                } else if is_row(local, f) {
                    out.push('\n');
                }
            }
            Event::Text(t) if in_text > 0 => {
                out.push_str(&t.decode().map_err(|_| Failure::NotDocument)?);
            }
            Event::CData(t) if in_text > 0 => {
                out.push_str(&t.decode().map_err(|_| Failure::NotDocument)?);
            }
            Event::GeneralRef(r) if in_text > 0 => {
                let c = if r.is_char_ref() {
                    r.resolve_char_ref().map_err(|_| Failure::NotDocument)?
                } else {
                    entity(&r)
                };
                out.extend(c);
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok((tidy(&out), false))
}

/// no long runs of empty lines and no tabs at the end of a table row
fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut empties = 0;
    for line in s.split('\n') {
        let line = line.trim_end_matches(['\t', ' ']);
        if line.is_empty() {
            empties += 1;
            if empties > 1 {
                continue;
            }
        } else {
            empties = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn zip_with(name: &str, body: &str) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(body.as_bytes()).unwrap();
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn word_paragraphs_and_tables() {
        let xml = r#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body>
<w:p><w:r><w:t>Hello </w:t></w:r><w:r><w:t>world &amp; co</w:t></w:r></w:p>
<w:p><w:r><w:instrText>PAGE</w:instrText><w:t>Second</w:t><w:tab/><w:t>tabbed</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>A1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B1</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
</w:body></w:document>"#;
        let p = preview(&zip_with("word/document.xml", xml)).unwrap();
        assert_eq!(p.text, "Hello world & co\nSecond\ttabbed\nA1 \tB1");
        assert!(!p.cut);
    }

    #[test]
    fn odt_text_with_spaces() {
        let xml = r#"<office:document-content xmlns:office="o" xmlns:text="t"><office:body><office:text>
<text:h>Title</text:h><text:p>one<text:s text:c="3"/>two<text:line-break/>three</text:p>
</office:text></office:body></office:document-content>"#;
        let p = preview(&zip_with("content.xml", xml)).unwrap();
        assert_eq!(p.text, "Title\none   two\nthree");
    }

    #[test]
    fn no_document_inside() {
        assert_eq!(preview(&zip_with("other.xml", "<a/>")), Err(Failure::NotDocument));
        assert_eq!(preview(b"not a zip at all"), Err(Failure::NotDocument));
    }

    #[test]
    fn doctype_is_refused() {
        let xml = r#"<!DOCTYPE x [<!ENTITY a "aaaa">]><w:document xmlns:w="x"><w:p><w:t>&a;</w:t></w:p></w:document>"#;
        assert_eq!(preview(&zip_with("word/document.xml", xml)), Err(Failure::NotDocument));
    }

    #[test]
    fn huge_text_is_cut() {
        let para = format!("<w:p><w:t>{}</w:t></w:p>", "x".repeat(1000));
        let xml = format!("<w:document xmlns:w=\"x\">{}</w:document>", para.repeat(1000));
        let p = preview(&zip_with("word/document.xml", &xml)).unwrap();
        assert!(p.cut);
        assert!(p.text.len() <= MAX_TEXT_BYTES + 4);
    }
}
