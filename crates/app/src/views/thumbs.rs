// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A small picture under a row of the mail list when the mail has a picture attached,
//! like outlook shows it. Only for rows on screen, two requests at a time (microsoft
//! throttles), and kept in the encrypted store: every mail is asked once.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui::{Context, Image, ImageFormat};
use mail::attachments::AttachmentInfo;

use crate::state::Shell;

/// requests at the same time, like the other background work
const IN_FLIGHT: usize = 2;
/// mails waiting for their turn, the rest is asked when it scrolls in again
const MAX_QUEUE: usize = 24;
/// forgotten (in memory, not in the store) past this many
const MAX_KNOWN: usize = 1000;
/// a bigger picture is not fetched for a thumbnail
const MAX_PICTURE_BYTES: u64 = 3 * 1024 * 1024;
/// the longest side of a thumbnail in pixels (shown at half, sharp on hidpi)
pub const THUMB_PX: u32 = 160;

enum Thumb {
    Asked,
    None,
    Some(Arc<Image>),
}

#[derive(Default)]
pub struct Thumbs {
    known: HashMap<String, Thumb>,
    queue: VecDeque<String>,
    busy: usize,
}

impl Thumbs {
    /// the ones that wait are of the account that was open
    pub(crate) fn forget_queue(&mut self) {
        self.queue.clear();
    }

    pub(crate) fn forget(&mut self) {
        self.queue.clear();
        self.known.clear();
    }

    pub fn get(&self, id: &str) -> Option<Arc<Image>> {
        match self.known.get(id) {
            Some(Thumb::Some(img)) => Some(img.clone()),
            _ => None,
        }
    }
}

fn store_key(id: &str) -> String {
    format!("thumb:{id}")
}

/// The first real picture of a mail: not inline (a logo in the text), not a link.
pub(crate) fn first_picture(list: &[AttachmentInfo]) -> Option<&AttachmentInfo> {
    let picture = |a: &AttachmentInfo| {
        let ct = a.content_type.to_ascii_lowercase();
        let name = a.name.to_ascii_lowercase();
        ct.starts_with("image/")
            || [".png", ".jpg", ".jpeg", ".gif"]
                .iter()
                .any(|e| name.ends_with(e))
    };
    list.iter().find(|a| {
        !a.inline
            && !a.is_item
            && a.link.is_none()
            && a.size > 0
            && a.size <= MAX_PICTURE_BYTES
            && picture(a)
    })
}

/// The picture made small, as png. None: no picture we can read.
pub(crate) fn make_thumb(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() as u64 > MAX_PICTURE_BYTES {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    // a decompression bomb stays out
    if img.width() > 12_000 || img.height() > 12_000 {
        return None;
    }
    let small = img.thumbnail(THUMB_PX, THUMB_PX);
    let mut png = Vec::new();
    small
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

impl Shell {
    /// Ask the thumbnails of these mails, the ones not known yet. Call it from render,
    /// it only queues and starts a few requests.
    pub fn want_thumbs<'a>(
        &mut self,
        ids: impl IntoIterator<Item = &'a str>,
        cx: &mut Context<Self>,
    ) {
        if self.demo
            || self.handle.is_none()
            || !self.settings.mail.list_thumbs
            // a download per mail in the list, that is fetching ahead too
            || !self.fetches_ahead(&self.active_id)
        {
            return;
        }
        for id in ids {
            if self.thumbs.known.contains_key(id)
                || self.thumbs.queue.iter().any(|q| q == id)
                || self.thumbs.queue.len() >= MAX_QUEUE
                // in an other mailbox, this session can not read it
                || self.other_owner(id).is_some()
            {
                continue;
            }
            self.thumbs.queue.push_back(id.to_owned());
        }
        self.next_thumbs(cx);
    }

    fn next_thumbs(&mut self, cx: &mut Context<Self>) {
        while self.thumbs.busy < IN_FLIGHT {
            let Some(id) = self.thumbs.queue.pop_front() else {
                return;
            };
            if self.thumbs.known.len() >= MAX_KNOWN {
                self.thumbs.known.clear();
            }
            let Some(h) = self.handle.clone() else {
                return;
            };
            self.thumbs.known.insert(id.clone(), Thumb::Asked);
            self.thumbs.busy += 1;
            let mid = id.clone();
            let generation = self.account_gen;
            let store = self.store.clone();
            // the store and the server both off the ui thread: this was asked from render
            // and the store lock can be held by the sync for a while
            let task = self.rt.spawn(async move {
                let key = store_key(&mid);
                let st = store.clone();
                let cached = tokio::task::spawn_blocking(move || {
                    st.lock().ok().and_then(|s| s.get_kv(&key).ok().flatten())
                })
                .await
                .ok()
                .flatten();
                // asked before: an empty one means "no picture"
                if let Some((png, _)) = cached {
                    return anyhow::Ok((!png.is_empty()).then_some(png));
                }
                let list = mail::attachments::list(&h, &mid).await?;
                let thumb = match first_picture(&list).cloned() {
                    Some(pic) => {
                        let bytes = mail::attachments::download(&h, &mid, &pic).await?;
                        tokio::task::spawn_blocking(move || make_thumb(&bytes)).await?
                    }
                    None => None,
                };
                // kept, also "no picture", so it is not asked again
                let now = chrono::Utc::now().timestamp();
                let (key, keep) = (store_key(&mid), thumb.clone());
                let saved = tokio::task::spawn_blocking(move || {
                    store
                        .lock()
                        .ok()
                        .map(|mut st| st.put_kv(&key, keep.as_deref().unwrap_or_default(), now))
                })
                .await;
                if let Ok(Some(Err(e))) = saved {
                    tracing::debug!("thumbnail not kept: {e}");
                }
                Ok(thumb)
            });
            cx.spawn(async move |this, cx| {
                let out = task.await;
                let _ = this.update(cx, |s, cx| {
                    s.thumbs.busy = s.thumbs.busy.saturating_sub(1);
                    // an other account is open now, there this id can be a other mail
                    if s.account_gen != generation {
                        // not asked then, else it never comes when that account is back
                        if matches!(s.thumbs.known.get(&id), Some(Thumb::Asked)) {
                            s.thumbs.known.remove(&id);
                        }
                        s.next_thumbs(cx);
                        return;
                    }
                    let png = match out {
                        Ok(Ok(p)) => Some(p),
                        Ok(Err(e)) => {
                            tracing::debug!("thumbnail: {e:#}");
                            None
                        }
                        Err(e) => {
                            tracing::debug!("thumbnail: {e}");
                            None
                        }
                    };
                    match png {
                        // known now: kept, also "no picture", so it is not asked again
                        Some(p) => {
                            let thumb = match p {
                                Some(png) => {
                                    let img = Arc::new(Image::from_bytes(ImageFormat::Png, png));
                                    // freed in gpui too once the list forgot it
                                    crate::image_release::watch(&img);
                                    Thumb::Some(img)
                                }
                                None => Thumb::None,
                            };
                            s.thumbs.known.insert(id, thumb);
                            cx.notify();
                        }
                        // a failure (throttled, offline): forgotten, asked again later
                        None => {
                            s.thumbs.known.remove(&id);
                        }
                    }
                    s.next_thumbs(cx);
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn att(name: &str, ct: &str, size: u64, inline: bool) -> AttachmentInfo {
        AttachmentInfo {
            id: name.into(),
            name: name.into(),
            content_type: ct.into(),
            size,
            inline,
            is_item: false,
            content_id: None,
            link: None,
        }
    }

    #[test]
    fn the_first_real_picture_is_taken() {
        let list = vec![
            att("logo.png", "image/png", 2_000, true),
            att("report.pdf", "application/pdf", 9_000, false),
            att("huge.jpg", "image/jpeg", MAX_PICTURE_BYTES + 1, false),
            att("photo.JPG", "application/octet-stream", 50_000, false),
        ];
        assert_eq!(
            first_picture(&list).map(|a| a.name.as_str()),
            Some("photo.JPG")
        );
        assert!(first_picture(&list[..3]).is_none());
    }

    #[test]
    fn a_picture_becomes_a_small_png() {
        let big = image::RgbImage::from_pixel(800, 400, image::Rgb([200, 30, 30]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(big)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let small = make_thumb(&png).unwrap();
        let back = image::load_from_memory(&small).unwrap();
        assert_eq!(back.width(), THUMB_PX);
        assert!(back.height() <= THUMB_PX);
        assert!(make_thumb(b"not a picture").is_none());
    }
}
