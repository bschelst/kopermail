// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The pictures in the text of a mail (logos and photos of a signature), out of the
//! local cache, or else from the memory of the app: the mails opened there lately.
//! Only what the app has, the mcp server never goes to the server itself.

use std::sync::Arc;

use base64::Engine as _;
use store::Store;

/// A picture the app holds in memory for a mail it showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemPicture {
    pub content_id: String,
    pub name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// The pictures in memory of one mail id, None when the app has none for it.
pub type PictureSource = Arc<dyn Fn(Option<&str>, &str) -> Option<Vec<MemPicture>> + Send + Sync>;

fn bare(cid: &str) -> &str {
    cid.trim().trim_start_matches('<').trim_end_matches('>')
}

/// biggest picture an agent gets, a signature logo is far under this
pub(crate) const MAX_PICTURE_BYTES: usize = 5 * 1024 * 1024;

/// One picture of the text, as get_message lists it.
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub(crate) struct PictureOut {
    /// the cid the html knows it by (src="cid:...")
    pub content_id: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
    /// the bytes are in the cache, get_picture can give it
    pub cached: bool,
}

/// one row of the kept attachment list, only the fields we need. The list is the json
/// the mail crate wrote, read loose so a new field there breaks nothing
#[derive(serde::Deserialize)]
struct Row {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    content_type: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    is_item: bool,
    content_id: Option<String>,
}

fn rows(store: &Store, message_id: &str) -> Result<Option<Vec<Row>>, store::StoreError> {
    let Some(text) = store.att_list(message_id)? else {
        return Ok(None);
    };
    // a broken list counts as no list, not as a error for the agent
    Ok(serde_json::from_str(&text).ok())
}

/// cid of a row, without the <> some mailers put around it
fn cid_of(r: &Row) -> Option<String> {
    let c = bare(r.content_id.as_deref()?);
    (!c.is_empty() && !r.is_item).then(|| c.to_owned())
}

/// The pictures of the mail in memory, as listed.
fn mem_list(store: &Store, mem: Option<&PictureSource>, message_id: &str) -> Option<Vec<PictureOut>> {
    let pics = mem?(store.owner().as_deref(), message_id)?;
    Some(
        pics.iter()
            .filter(|p| !bare(&p.content_id).is_empty())
            .map(|p| PictureOut {
                content_id: bare(&p.content_id).to_owned(),
                name: p.name.clone(),
                content_type: p.content_type.clone(),
                size: p.bytes.len() as u64,
                cached: true,
            })
            .collect(),
    )
}

/// The pictures of the text, None when the app never kept the attachment list and
/// has none in memory either.
pub(crate) fn list(
    store: &Store,
    message_id: &str,
    mem: Option<&PictureSource>,
) -> Result<Option<Vec<PictureOut>>, store::StoreError> {
    let Some(rows) = rows(store, message_id)? else {
        return Ok(mem_list(store, mem, message_id));
    };
    let mut out = Vec::new();
    for r in &rows {
        let Some(cid) = cid_of(r) else { continue };
        let cached = store.att_file(message_id, &r.id)?.is_some();
        out.push(PictureOut {
            content_id: cid,
            name: r.name.clone(),
            content_type: r.content_type.clone(),
            size: r.size,
            cached,
        });
    }
    Ok(Some(out))
}

/// What a picture is by its first bytes. Only plain bitmaps: no svg, that can carry
/// script, and no name or header of the sender is trusted
pub(crate) fn image_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Why get_picture gives nothing, said the same for missing and not cached when that
/// tells an agent nothing new
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NoPicture {
    NotFound,
    NotCached,
    TooBig,
    NotAPicture,
}

impl NoPicture {
    pub(crate) fn text(&self) -> &'static str {
        match self {
            Self::NotFound => "no picture with that content_id in this mail",
            Self::NotCached => "the picture is not in the local cache: open the mail in Kopermail first, or make the folder available offline",
            Self::TooBig => "the picture is too big",
            Self::NotAPicture => "that file is not a png, jpeg, gif or webp picture",
        }
    }
}

/// The checks every picture goes thru, from the cache or from memory
fn checked(bytes: &[u8]) -> Result<(String, &'static str), NoPicture> {
    if bytes.len() > MAX_PICTURE_BYTES {
        return Err(NoPicture::TooBig);
    }
    let mime = image_type(bytes).ok_or(NoPicture::NotAPicture)?;
    Ok((base64::engine::general_purpose::STANDARD.encode(bytes), mime))
}

/// One picture as base64 with its type: the cache first, then the memory of the app.
pub(crate) fn get(
    store: &Store,
    message_id: &str,
    content_id: &str,
    mem: Option<&PictureSource>,
) -> Result<Result<(String, &'static str), NoPicture>, store::StoreError> {
    let kept = get_kept(store, message_id, content_id)?;
    if kept != Err(NoPicture::NotCached) {
        return Ok(kept);
    }
    let want = bare(content_id);
    let found = mem
        .and_then(|m| m(store.owner().as_deref(), message_id))
        .and_then(|pics| pics.into_iter().find(|p| bare(&p.content_id) == want));
    Ok(match found {
        Some(p) => checked(&p.bytes),
        None => kept,
    })
}

fn get_kept(store: &Store, message_id: &str, content_id: &str) -> Result<Result<(String, &'static str), NoPicture>, store::StoreError> {
    let want = bare(content_id);
    let Some(rows) = rows(store, message_id)? else {
        return Ok(Err(NoPicture::NotCached));
    };
    let Some(row) = rows.iter().find(|r| cid_of(r).as_deref() == Some(want)) else {
        return Ok(Err(NoPicture::NotFound));
    };
    let Some(bytes) = store.att_file(message_id, &row.id)? else {
        return Ok(Err(NoPicture::NotCached));
    };
    Ok(checked(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0];

    fn store_with_pictures() -> Store {
        let mut s = Store::open_in_memory().unwrap();
        let list = serde_json::json!([
            {"id": "a1", "name": "logo.png", "content_type": "image/png", "size": 10,
             "inline": true, "is_item": false, "content_id": "<logo@x>", "link": null},
            {"id": "a2", "name": "photo.jpg", "content_type": "image/jpeg", "size": 99,
             "inline": true, "is_item": false, "content_id": "photo@x", "link": null},
            {"id": "a3", "name": "evil.svg", "content_type": "image/svg+xml", "size": 5,
             "inline": true, "is_item": false, "content_id": "svg@x", "link": null},
            {"id": "a4", "name": "report.pdf", "content_type": "application/pdf", "size": 5,
             "inline": false, "is_item": false, "content_id": null, "link": null}
        ]);
        s.put_att_list("m1", &list.to_string()).unwrap();
        s.put_att_file("m1", "a1", PNG).unwrap();
        s.put_att_file("m1", "a3", b"<svg onload='x'></svg>").unwrap();
        s
    }

    #[test]
    fn lists_only_the_pictures_of_the_text() {
        let s = store_with_pictures();
        let l = list(&s, "m1", None).unwrap().unwrap();
        let ids: Vec<_> = l.iter().map(|p| (p.content_id.as_str(), p.cached)).collect();
        assert_eq!(ids, [("logo@x", true), ("photo@x", false), ("svg@x", true)]);
        assert!(list(&s, "other", None).unwrap().is_none());
    }

    #[test]
    fn gives_a_cached_bitmap_and_refuses_the_rest() {
        let s = store_with_pictures();
        let (b64, mime) = get(&s, "m1", "<logo@x>", None).unwrap().unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(b64).unwrap(), PNG);
        assert_eq!(get(&s, "m1", "photo@x", None).unwrap(), Err(NoPicture::NotCached));
        assert_eq!(get(&s, "m1", "svg@x", None).unwrap(), Err(NoPicture::NotAPicture));
        assert_eq!(get(&s, "m1", "nope@x", None).unwrap(), Err(NoPicture::NotFound));
        assert_eq!(get(&s, "m9", "logo@x", None).unwrap(), Err(NoPicture::NotCached));
    }

    fn memory() -> PictureSource {
        Arc::new(|_, id: &str| {
            (id == "open").then(|| {
                vec![
                    MemPicture { content_id: "<sig@x>".into(), name: "sig.png".into(), content_type: "image/png".into(), bytes: PNG.to_vec() },
                    MemPicture { content_id: "evil@x".into(), name: "e.svg".into(), content_type: "image/svg+xml".into(), bytes: b"<svg/>".to_vec() },
                ]
            })
        })
    }

    #[test]
    fn a_mail_opened_in_the_app_gives_its_pictures_from_memory() {
        let s = Store::open_in_memory().unwrap();
        let mem = memory();
        let l = list(&s, "open", Some(&mem)).unwrap().unwrap();
        assert_eq!(l[0].content_id, "sig@x");
        assert!(l[0].cached);
        assert_eq!(get(&s, "open", "sig@x", Some(&mem)).unwrap().unwrap().1, "image/png");
        // the same checks as from the cache
        assert_eq!(get(&s, "open", "evil@x", Some(&mem)).unwrap(), Err(NoPicture::NotAPicture));
        assert_eq!(get(&s, "open", "nope@x", Some(&mem)).unwrap(), Err(NoPicture::NotCached));
        assert!(list(&s, "closed", Some(&mem)).unwrap().is_none());
        // the kept list wins over memory
        let kept = store_with_pictures();
        let mem_m1: PictureSource = Arc::new(|_, _| Some(Vec::new()));
        assert_eq!(list(&kept, "m1", Some(&mem_m1)).unwrap().unwrap().len(), 3);
    }
}
