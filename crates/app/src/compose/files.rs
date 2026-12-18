// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading picked files for attachments, and the content type guess.

use std::path::PathBuf;

use gpui::{Context, ImageFormat};
use mail::{Attachment, MAX_TOTAL_ATTACHMENT_BYTES};

pub(crate) fn guess_content_type(name: &str) -> &'static str {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "ics" => "text/calendar",
        "eml" => "message/rfc822",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "xls" => "application/vnd.ms-excel",
        "ppt" => "application/vnd.ms-powerpoint",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// Read the picked files. One file over the per file limit, or a total over the mail
/// limit, refuses the whole pick with the reason.
pub(crate) fn read_attachments(
    paths: Vec<PathBuf>,
    already: u64,
) -> Result<Vec<Attachment>, String> {
    let mut total = already;
    let mut out = Vec::new();
    for path in paths {
        let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if !meta.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".into());
        // a big file goes in pieces, one file can be as big as the whole mail may be
        if meta.len() > MAX_TOTAL_ATTACHMENT_BYTES as u64 {
            return Err(format!(
                "{name} is {} MB, a mail can carry {} MB at most",
                meta.len().div_ceil(1024 * 1024),
                MAX_TOTAL_ATTACHMENT_BYTES / (1024 * 1024)
            ));
        }
        total = total.saturating_add(meta.len());
        if total > MAX_TOTAL_ATTACHMENT_BYTES as u64 {
            return Err(format!(
                "Attachments are limited to {} MB per mail",
                MAX_TOTAL_ATTACHMENT_BYTES / (1024 * 1024)
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let content_type = guess_content_type(&name).to_owned();
        out.push(Attachment {
            name,
            content_type,
            bytes,
            inline_id: None,
        });
    }
    Ok(out)
}

/// A pasted picture as mail attachment bytes: png, jpeg and gif stay, the rest (a bmp
/// from a windows screenshot) becomes png.
pub(crate) fn pasted_picture(image: &gpui::Image) -> Option<(&'static str, &'static str, Vec<u8>)> {
    match image.format {
        ImageFormat::Png => Some(("png", "image/png", image.bytes.clone())),
        ImageFormat::Jpeg => Some(("jpg", "image/jpeg", image.bytes.clone())),
        ImageFormat::Gif => Some(("gif", "image/gif", image.bytes.clone())),
        _ => {
            let decoded = image::load_from_memory(&image.bytes).ok()?;
            let mut png = Vec::new();
            decoded
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .ok()?;
            Some(("png", "image/png", png))
        }
    }
}

impl super::ComposeView {
    /// A picture pasted in the text: an inline attachment, like Insert picture.
    pub(crate) fn paste_picture(&mut self, image: &gpui::Image, cx: &mut Context<Self>) {
        if !self.html {
            self.error = Some("Pictures in the text need HTML, turn HTML on".into());
            cx.notify();
            return;
        }
        let Some((ext, content_type, bytes)) = pasted_picture(image) else {
            self.error = Some("The pasted picture could not be read".into());
            cx.notify();
            return;
        };
        let already: usize = self.attachments.iter().map(|a| a.bytes.len()).sum();
        if already.saturating_add(bytes.len()) > MAX_TOTAL_ATTACHMENT_BYTES {
            self.error = Some("The picture is too big for this mail".into());
            cx.notify();
            return;
        }
        let n = self.attachments.len() + 1;
        let cid = format!(
            "pasted{n}.{}@kopermail",
            chrono::Utc::now().timestamp_millis()
        );
        let file = Attachment {
            name: format!("picture{n}.{ext}"),
            content_type: content_type.into(),
            bytes,
            inline_id: Some(cid.clone()),
        };
        match super::picture_of(&file) {
            Some(pic) => {
                self.editor
                    .update(cx, |e, cx| e.insert_picture(&cid, pic, cx));
                self.attachments.push(file);
            }
            None => self.error = Some("The pasted picture could not be read".into()),
        }
        cx.notify();
    }

    /// The files of pictures that came in with pasted html. When they can not go
    /// along the pictures go out of the text again, a mail never goes with a broken one.
    pub(crate) fn paste_files(&mut self, files: Vec<Attachment>, cx: &mut Context<Self>) {
        let already: usize = self.attachments.iter().map(|a| a.bytes.len()).sum();
        let added: usize = files.iter().map(|a| a.bytes.len()).sum();
        let why = if !self.html {
            Some("Pictures in the text need HTML, turn HTML on")
        } else if already.saturating_add(added) > MAX_TOTAL_ATTACHMENT_BYTES {
            Some("The pictures are too big for this mail")
        } else {
            None
        };
        match why {
            Some(why) => {
                let cids: Vec<String> = files.iter().filter_map(|f| f.inline_id.clone()).collect();
                self.editor.update(cx, |e, cx| {
                    e.drop_pictures(&cids, cx);
                    e.forget_pictures(&cids);
                });
                self.error = Some(why.into());
            }
            None => self.attachments.extend(files),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types() {
        assert_eq!(guess_content_type("Report.PDF"), "application/pdf");
        assert_eq!(guess_content_type("noext"), "application/octet-stream");
    }

    #[test]
    fn attachment_limits() {
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("a.txt");
        std::fs::write(&small, b"hi").unwrap();
        let ok = read_attachments(vec![small.clone()], 0).unwrap();
        assert_eq!(
            (ok[0].name.as_str(), ok[0].content_type.as_str()),
            ("a.txt", "text/plain")
        );
        assert!(read_attachments(vec![small], MAX_TOTAL_ATTACHMENT_BYTES as u64).is_err());
    }

    #[test]
    fn a_pasted_bmp_becomes_png() {
        let mut bmp = Vec::new();
        image::RgbImage::new(2, 2)
            .write_to(&mut std::io::Cursor::new(&mut bmp), image::ImageFormat::Bmp)
            .unwrap();
        let img = gpui::Image::from_bytes(ImageFormat::Bmp, bmp);
        let (ext, ct, png) = super::pasted_picture(&img).unwrap();
        assert_eq!((ext, ct), ("png", "image/png"));
        assert!(png.starts_with(b"\x89PNG"));
        let jpg = gpui::Image::from_bytes(ImageFormat::Jpeg, vec![1, 2]);
        assert_eq!(super::pasted_picture(&jpg).map(|p| p.1), Some("image/jpeg"));
        let junk = gpui::Image::from_bytes(ImageFormat::Webp, vec![1, 2]);
        assert!(super::pasted_picture(&junk).is_none());
    }
}
