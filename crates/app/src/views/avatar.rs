// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Round person pictures like outlook: the profile photo when microsoft has one, else
//! the initials on a colour that is always the same for the same person.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui::{
    AnyElement, Context, FontWeight, Image, ImageFormat, IntoElement, ParentElement, Styled, div,
    px,
};

use crate::state::Shell;

/// photos asked at the same time, the proxy does not like a burst
const IN_FLIGHT: usize = 3;
/// addresses remembered, a long session does not grow without end
const MAX_KNOWN: usize = 2000;

pub enum Photo {
    Asked,
    None,
    Some(Arc<Pic>),
}

/// sizes of one photo kept, there are only a few places that show it
const MAX_SIZES: usize = 6;

/// A photo in full, and copies made for the exact pixels of where it shows. gpui
/// scales a big picture down without care, a 96 px photo in a 28 px circle went blurry.
pub struct Pic {
    src: image::RgbaImage,
    sized: std::sync::Mutex<HashMap<u32, Arc<Image>>>,
}

impl Pic {
    /// The photo at `px` device pixels square.
    pub fn at(&self, px: u32) -> Option<Arc<Image>> {
        let px = px.clamp(8, 512);
        let mut sized = self.sized.lock().ok()?;
        if let Some(img) = sized.get(&px) {
            return Some(img.clone());
        }
        let small =
            image::imageops::resize(&self.src, px, px, image::imageops::FilterType::Lanczos3);
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(small)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .ok()?;
        let img = Arc::new(Image::from_bytes(ImageFormat::Png, png));
        if sized.len() >= MAX_SIZES {
            sized.clear();
        }
        sized.insert(px, img.clone());
        Some(img)
    }
}

#[derive(Default)]
pub struct Photos {
    known: HashMap<String, Photo>,
    queue: VecDeque<String>,
    busy: usize,
}

impl Photos {
    pub fn get(&self, address: &str) -> Option<Arc<Pic>> {
        match self.known.get(&address.to_ascii_lowercase()) {
            Some(Photo::Some(img)) => Some(img.clone()),
            _ => None,
        }
    }

    fn wants(&self, key: &str) -> bool {
        !self.known.contains_key(key) && !self.queue.iter().any(|q| q == key)
    }
}

/// "Bart Schelstraete (JSEB C)" gives "BS", an address gives its first letter.
pub fn initials(name: &str) -> String {
    let out: String = name
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.starts_with('('))
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .collect();
    out.to_uppercase()
}

/// The same person always gets the same colour.
pub fn color(name: &str) -> gpui::Hsla {
    let h = name
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
    gpui::hsla((h % 360) as f32 / 360., 0.45, 0.42, 1.)
}

/// The avatar element, `size` in logical pixels, `scale` of the window.
pub fn avatar(name: &str, photo: Option<Arc<Pic>>, size: f32, scale: f32) -> AnyElement {
    let device = (size * scale.max(1.)).round() as u32;
    match photo.and_then(|p| p.at(device)) {
        Some(img) => gpui::img(img)
            .size(px(size))
            .flex_none()
            .rounded_full()
            .into_any_element(),
        None => div()
            .size(px(size))
            .flex_none()
            .rounded_full()
            .bg(color(name))
            .text_color(gpui::white())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px((size * 0.4).max(9.)))
            .flex()
            .items_center()
            .justify_center()
            .child(initials(name))
            .into_any_element(),
    }
}

impl Shell {
    /// Ask the photo of these senders, the ones not known yet. Call it from render, it
    /// only queues and starts a few requests.
    pub fn want_photos<'a>(
        &mut self,
        addresses: impl IntoIterator<Item = &'a str>,
        cx: &mut Context<Self>,
    ) {
        if self.demo || self.handle.is_none() {
            return;
        }
        for a in addresses {
            let key = a.trim().to_ascii_lowercase();
            if mail::bare_address(&key).is_none() || !self.photos.wants(&key) {
                continue;
            }
            self.photos.queue.push_back(key);
        }
        self.next_photos(cx);
    }

    fn next_photos(&mut self, cx: &mut Context<Self>) {
        while self.photos.busy < IN_FLIGHT {
            let Some(key) = self.photos.queue.pop_front() else {
                return;
            };
            let Some(h) = self.handle.clone() else {
                return;
            };
            if self.photos.known.len() >= MAX_KNOWN {
                self.photos.known.clear();
            }
            self.photos.known.insert(key.clone(), Photo::Asked);
            self.photos.busy += 1;
            let addr = key.clone();
            let task = self
                .rt
                .spawn(async move { mail::user_photo(&h, &addr).await });
            cx.spawn(async move |this, cx| {
                let found = match task.await {
                    Ok(Ok(Some(bytes))) => to_pic(&bytes),
                    Ok(Err(e)) => {
                        // the first few in the log, so a refused route is seen; then quiet
                        static SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                        if SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 5 {
                            tracing::info!("sender photo: {e:#}");
                        } else {
                            tracing::debug!("sender photo: {e:#}");
                        }
                        None
                    }
                    _ => None,
                };
                let _ = this.update(cx, |shell, cx| {
                    shell.photos.busy = shell.photos.busy.saturating_sub(1);
                    let had = found.is_some();
                    shell
                        .photos
                        .known
                        .insert(key, found.map_or(Photo::None, Photo::Some));
                    shell.next_photos(cx);
                    if had {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
}

/// A photo from the server, None when it is no picture we can read.
pub fn to_pic(bytes: &[u8]) -> Option<Arc<Pic>> {
    // the server sends small photos, a huge one is not decoded
    if bytes.len() > 4 * 1024 * 1024 {
        return None;
    }
    // the size from the header first: a small file that says it is huge is not decoded
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if w > 4096 || h > 4096 {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    // a square from the middle, the circle crops it like outlook
    let side = img.width().min(img.height());
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    Some(Arc::new(Pic {
        src: img.crop_imm(x, y, side, side).to_rgba8(),
        sized: std::sync::Mutex::new(HashMap::new()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_skip_the_brackets() {
        assert_eq!(initials("Bart Schelstraete (JSEB C)"), "BS");
        assert_eq!(initials("ITMS Service Desk Europe"), "IS");
        assert_eq!(initials("noreply@x.com"), "N");
        assert_eq!(initials(""), "");
    }
}
