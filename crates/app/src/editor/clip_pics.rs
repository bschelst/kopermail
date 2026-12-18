// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pictures that go along with a copy: in the html of the editor a picture is a `cid:`
//! that only this editor knows (a inline file of the mail). On the clipboard and in a
//! saved signature it is a `data:` picture, so a other editor (the signature one, a
//! other mail, a other program) gets the picture itself.

use std::collections::HashMap;

use base64::Engine as _;
use mail::Attachment;

use super::layout::Picture;

/// one picture bigger then this stays a cid (it is lost outside this editor)
const MAX_ONE: usize = 2 * 1024 * 1024;
/// all pictures of one copy together
const MAX_ALL: usize = 8 * 1024 * 1024;
/// pictures tried from one paste, also the ones that failed
const MAX_PASTED: usize = 20;
/// a pasted html bigger then this keeps no pictures (they go, the text stays)
const MAX_HTML: usize = 16 * 1024 * 1024;
/// a data: address longer then this is no picture we take, before it is decoded
const MAX_URL: usize = MAX_ONE / 3 * 4 + 100;
/// the attribute with the cid the picture had, a paste in the same editor uses that one
const MARK: &str = " data-kcid=\"";

fn mime_of(f: gpui::ImageFormat) -> Option<&'static str> {
    match f {
        gpui::ImageFormat::Png => Some("image/png"),
        gpui::ImageFormat::Jpeg => Some("image/jpeg"),
        gpui::ImageFormat::Gif => Some("image/gif"),
        _ => None,
    }
}

/// The cid pictures of `html` as data: ones. `mark`: the cid goes along (for the
/// clipboard), a saved signature does not need it. Also how many pictures stayed a cid
/// because they were too big.
pub(crate) fn cids_to_data(
    html: &str,
    pictures: &HashMap<String, Picture>,
    mark: bool,
) -> (String, usize) {
    const SRC: &str = "src=\"cid:";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let (mut total, mut left) = (0usize, 0usize);
    while let Some(i) = rest.find(SRC) {
        out.push_str(&rest[..i]);
        let after = &rest[i + SRC.len()..];
        let Some(end) = after.find('"') else {
            rest = &rest[i..];
            break;
        };
        let cid = &after[..end];
        let data = pictures
            .get(cid)
            .and_then(|p| Some((mime_of(p.image.format)?, &p.image.bytes)))
            .filter(|(_, b)| b.len() <= MAX_ONE && total + b.len() <= MAX_ALL);
        match data {
            Some((mime, bytes)) => {
                total += bytes.len();
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                out.push_str(&format!("src=\"data:{mime};base64,{b64}\""));
                if mark {
                    out.push_str(&format!("{MARK}{cid}\""));
                }
            }
            None => {
                left += usize::from(pictures.contains_key(cid));
                out.push_str(&rest[i..i + SRC.len() + end + 1]);
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    (out, left)
}

/// A pasted picture that is new for this editor: its file and how it is drawn.
pub(crate) struct NewPicture {
    pub file: Attachment,
    pub picture: Picture,
}

/// The data: pictures of a pasted html as cid ones. One that has its cid in this
/// editor (`has`) uses it again, the others are new pictures. A data: thing that is no
/// picture we read goes, the rest of the text stays.
pub(crate) fn data_to_cids(
    html: &str,
    has: &dyn Fn(&str) -> bool,
    stamp: i64,
) -> (String, Vec<NewPicture>) {
    const SRC: &str = "src=\"data:";
    let mut out = String::with_capacity(html.len().min(1 << 20));
    let mut new = Vec::new();
    if html.len() > MAX_HTML {
        return (html.to_owned(), new);
    }
    let mut tried = 0usize;
    let mut rest = html;
    while let Some(i) = rest.find(SRC) {
        out.push_str(&rest[..i]);
        let after = &rest[i + SRC.len()..];
        let Some(end) = after.find('"') else {
            rest = &rest[i..];
            break;
        };
        let url = &after[..end];
        rest = &after[end + 1..];
        // our own copy says which cid it was
        let kcid = rest
            .strip_prefix(MARK)
            .and_then(|r| r.find('"').map(|e| (&r[..e], &r[e + 1..])));
        if let Some((cid, tail)) = kcid {
            rest = tail;
            if has(cid) {
                out.push_str(&format!("src=\"cid:{cid}\""));
                continue;
            }
        }
        tried += 1;
        let made = (tried <= MAX_PASTED && url.len() <= MAX_URL)
            .then(|| crate::compose::sig_exact::picture_of_data(url))
            .flatten()
            .filter(|(_, bytes)| bytes.len() <= MAX_ONE)
            .and_then(|(mime, bytes)| {
                let n = new.len() + 1;
                let ext = mime.rsplit('/').next().unwrap_or("png").to_owned();
                let cid = format!("copied{n}.{stamp}@kopermail");
                let file = Attachment {
                    name: format!("picture{n}.{ext}"),
                    content_type: mime,
                    bytes,
                    inline_id: Some(cid),
                };
                let picture = crate::compose::picture_of(&file)?;
                Some(NewPicture { file, picture })
            });
        match made {
            Some(p) => {
                let cid = p.file.inline_id.clone().unwrap_or_default();
                out.push_str(&format!("src=\"cid:{cid}\""));
                new.push(p);
            }
            None => out.push_str("src=\"\""),
        }
    }
    out.push_str(rest);
    (out, new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    // a 1x1 png
    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    fn pics() -> HashMap<String, Picture> {
        let bytes = base64::engine::general_purpose::STANDARD.decode(DOT).unwrap();
        let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes));
        HashMap::from([("a@x".to_string(), Picture { image, width: 1., height: 1. })])
    }

    #[test]
    fn a_copy_carries_the_picture_and_a_paste_takes_it() {
        let html = r#"<p><img src="cid:a@x" width="1"> and <img src="cid:gone@x"></p>"#;
        let (out, left) = cids_to_data(html, &pics(), true);
        assert_eq!(left, 0);
        assert!(out.contains(&format!(r#"src="data:image/png;base64,{DOT}" data-kcid="a@x" width="1""#)));
        assert!(out.contains(r#"src="cid:gone@x""#));
        // the same editor: its own cid again, nothing new
        let (same, new) = data_to_cids(&out, &|c| c == "a@x", 7);
        assert!(same.contains(r#"<img src="cid:a@x" width="1">"#));
        assert!(new.is_empty());
        // a other editor: a new picture with its file
        let (other, new) = data_to_cids(&out, &|_| false, 7);
        assert_eq!(new.len(), 1);
        assert!(other.contains(r#"src="cid:copied1.7@kopermail" width="1""#));
        assert_eq!(new[0].file.content_type, "image/png");
        // a saved signature: no mark
        assert!(!cids_to_data(html, &pics(), false).0.contains("data-kcid"));
        // the real html of the editor has src first, the scan counts on that
        let mut doc = richtext::Doc::new();
        let _ = doc.insert_image(richtext::Pos::default(), "a@x");
        let real = richtext::to_html(&doc);
        assert!(cids_to_data(&real, &pics(), false).0.contains("src=\"data:image/png"), "{real}");
    }

    #[test]
    fn junk_data_goes() {
        let (out, new) = data_to_cids(r#"<img src="data:text/html;base64,PGI+"> hi"#, &|_| false, 1);
        assert_eq!(out, r#"<img src=""> hi"#);
        assert!(new.is_empty());
        let (out, _) = data_to_cids(r#"<img src="data:image/png;base64,AAA"#, &|_| false, 1);
        assert!(out.ends_with("AAA"));
    }
}
