// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Round person pictures like outlook: the profile photo when microsoft has one, else
//! the initials on a colour that is always the same for the same person.

use std::collections::{HashMap, HashSet, VecDeque};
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
/// addresses waiting for their photo, the oldest drop off
const MAX_QUEUE: usize = 200;
/// a longer one is no address, the cache refuses it too
const MAX_ADDRESS: usize = store::MAX_PHOTO_ADDRESS;
/// the biggest a photo is kept in memory, in pixels square
const MAX_SRC: u32 = 256;

pub enum Photo {
    Asked,
    None,
    /// the request failed (session still starting, a refusal): asked again later
    Failed(std::time::Instant),
    Some(Arc<Pic>),
}

/// a failed photo is asked again after this
const RETRY_FAILED: std::time::Duration = std::time::Duration::from_secs(120);

/// sizes of one photo kept, there are only a few places that show it
const MAX_SIZES: usize = 8;
/// the biggest photo decoded, in pixels: 2048 square is 16 MB while decoding
const MAX_DECODE: u32 = 2048;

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
        // catmull-rom: sharp enough for a small circle and a lot cheaper then lanczos,
        // this runs in render the first time a size is shown
        let small =
            image::imageops::resize(&self.src, px, px, image::imageops::FilterType::CatmullRom);
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(small)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .ok()?;
        let img = Arc::new(Image::from_bytes(ImageFormat::Png, png));
        if sized.len() >= MAX_SIZES
            && let Some(k) = sized.keys().next().copied()
        {
            sized.remove(&k);
        }
        sized.insert(px, img.clone());
        Some(img)
    }
}

#[derive(Default)]
pub struct Photos {
    known: HashMap<String, Photo>,
    queue: VecDeque<String>,
    /// the same as `queue`, to look up quick (this runs every frame)
    queued: HashSet<String>,
    busy: usize,
    /// raised on a account switch: answers asked before are dropped
    generation: u64,
    /// a read-only connection on the cache of the open account, opened in the
    /// background on first use
    reader: Option<Reader>,
    /// the setting is off: no photos asked or shown, the initials only
    off: bool,
}

impl Photos {
    pub fn get(&self, address: &str) -> Option<Arc<Pic>> {
        if self.off {
            return None;
        }
        match self.known.get(&address.to_ascii_lowercase()) {
            Some(Photo::Some(img)) => Some(img.clone()),
            _ => None,
        }
    }

    /// An other account: its own cache file, the photos in memory stay (an address is
    /// the same person).
    pub fn set_off(&mut self, off: bool) {
        self.off = off;
        if off {
            self.queue.clear();
            self.queued.clear();
        }
    }

    /// Nothing in memory, after the saved ones were cleared. A running request
    /// still lands, that is a fresh one.
    pub fn forget_all(&mut self) {
        self.known.clear();
        self.queue.clear();
        self.queued.clear();
    }

    /// An other account. Its own cache file, and the answers still running are of
    /// the old tenant: dropped. The photos found stay, an address is the same person.
    pub fn forget_disk(&mut self) {
        self.reader = None;
        self.generation = self.generation.wrapping_add(1);
        self.known.retain(|_, p| matches!(p, Photo::Some(_)));
    }

    fn wants(&self, key: &str) -> bool {
        let again = match self.known.get(key) {
            None => true,
            Some(Photo::Failed(at)) => at.elapsed() >= RETRY_FAILED,
            Some(_) => false,
        };
        again && !self.queued.contains(key)
    }

    fn push(&mut self, key: String) {
        // a long scroll asks many, the newest ones are the ones on screen
        if self.queue.len() >= MAX_QUEUE
            && let Some(old) = self.queue.pop_front()
        {
            self.queued.remove(&old);
        }
        self.queued.insert(key.clone());
        self.queue.push_back(key);
    }

    fn pop(&mut self) -> Option<String> {
        let key = self.queue.pop_front()?;
        self.queued.remove(&key);
        Some(key)
    }

    /// Room for one more: "no photo" and failures go first, the photos last.
    fn make_room(&mut self) {
        if self.known.len() < MAX_KNOWN {
            return;
        }
        self.known.retain(|_, p| matches!(p, Photo::Some(_) | Photo::Asked));
        if self.known.len() >= MAX_KNOWN {
            self.known.retain(|_, p| matches!(p, Photo::Asked));
        }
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
        if self.demo || self.handle.is_none() || self.photos.off {
            return;
        }
        for a in addresses {
            let key = a.trim().to_ascii_lowercase();
            if key.len() > MAX_ADDRESS
                || mail::bare_address(&key).is_none()
                || !self.photos.wants(&key)
            {
                continue;
            }
            self.photos.push(key);
        }
        self.next_photos(cx);
    }

    fn next_photos(&mut self, cx: &mut Context<Self>) {
        while self.photos.busy < IN_FLIGHT && !self.photos.off {
            let Some(h) = self.handle.clone() else {
                return;
            };
            let Some(key) = self.photos.pop() else {
                return;
            };
            self.photos.make_room();
            self.photos.known.insert(key.clone(), Photo::Asked);
            let generation = self.photos.generation;
            self.photos.busy += 1;
            let disk = self.photo_disk();
            let addr = key.clone();
            let task = self.rt.spawn(async move { fetch(&h, &addr, disk).await });
            cx.spawn(async move |this, cx| {
                let got = task.await.unwrap_or_else(|e| {
                    tracing::debug!("sender photo task crashed: {e}");
                    Fetched::Failed
                });
                let _ = this.update(cx, |shell, cx| {
                    shell.photos.busy = shell.photos.busy.saturating_sub(1);
                    // an other account meanwhile: not its answer, the next ones go on
                    if shell.photos.generation != generation {
                        shell.next_photos(cx);
                        return;
                    }
                    let had = matches!(got, Fetched::Pic(_));
                    shell.photos.known.insert(key, match got {
                        Fetched::Pic(p) => Photo::Some(p),
                        Fetched::NoPhoto => Photo::None,
                        Fetched::Failed => Photo::Failed(std::time::Instant::now()),
                    });
                    shell.next_photos(cx);
                    if had {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// The kept photos of every account gone, from disk and from memory. In the
    /// background: a running sync may hold a cache for a while.
    pub(crate) fn clear_saved_photos(&mut self, cx: &mut Context<Self>) {
        let stores: Vec<Shared> = std::iter::once(self.store.clone())
            .chain(self.others.iter().map(|o| o.store.clone()))
            .collect();
        self.photos.forget_all();
        let task = self.rt.spawn_blocking(move || {
            let mut removed = 0;
            for st in stores {
                let mut st = st.lock().map_err(|_| "a cache is broken".to_owned())?;
                removed += st.clear_photos().map_err(|e| e.to_string())?;
            }
            Ok::<usize, String>(removed)
        });
        cx.spawn(async move |this, cx| {
            let out = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match out {
                    Ok(n) => format!("Saved photos cleared ({n})"),
                    Err(e) => {
                        tracing::warn!("photo cache not cleared: {e}");
                        "The saved photos could not be cleared, see the log".into()
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// The disk cache of the open account: a reader of its own (a long sync on the
    /// main connection does not hold the photos up) and the main one to write. None
    /// while the store is busy, then that photo comes from the server only.
    fn photo_disk(&mut self) -> Option<Disk> {
        if self.photos.reader.is_none() {
            // only the path and key are taken here, the file is opened in the background
            let spec = self.store.try_lock().ok()?.reader_spec()?;
            self.photos.reader = Some(Reader {
                spec,
                conn: Default::default(),
            });
        }
        Some(Disk {
            reader: self.photos.reader.clone()?,
            writer: self.store.clone(),
        })
    }
}

type Shared = Arc<std::sync::Mutex<store::Store>>;

/// The read-only connection of one cache, opened on the first read. A failed open
/// stays failed (Some(None)), it is not tried for every photo.
#[derive(Clone)]
pub struct Reader {
    spec: store::ReaderSpec,
    conn: Arc<std::sync::Mutex<Option<Option<store::Store>>>>,
}

/// Where the photos of the open account are kept on disk (encrypted, in its cache).
pub struct Disk {
    reader: Reader,
    writer: Shared,
}

enum Fetched {
    Pic(Arc<Pic>),
    NoPhoto,
    Failed,
}

/// a photo from the disk is shown without asking the server for this long
const DISK_FRESH: i64 = 7 * 24 * 3600;
/// "no photo" on disk is asked again sooner, someone may have added one
const DISK_NONE_FRESH: i64 = 24 * 3600;

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Photo,
    NoPhoto,
    AskServer,
}

/// What a row of the disk cache is worth at `now`.
fn verdict(c: &store::CachedPhoto, now: i64) -> Verdict {
    let age = now.saturating_sub(c.saved);
    // a clock that went back makes a negative age: not fresh then
    match &c.bytes {
        Some(_) if (0..DISK_FRESH).contains(&age) => Verdict::Photo,
        None if (0..DISK_NONE_FRESH).contains(&age) => Verdict::NoPhoto,
        _ => Verdict::AskServer,
    }
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The photo of one address: the disk when it is fresh, else the server (and that
/// answer is kept). When the server fails, an older photo from the disk is still
/// better then the initials. Reading, decoding and writing all off the UI thread.
async fn fetch(h: &session::SessionHandle, addr: &str, disk: Option<Disk>) -> Fetched {
    let cached = match &disk {
        Some(d) => read_disk(d.reader.clone(), addr.to_owned()).await,
        None => None,
    };
    if let Some(c) = &cached {
        match verdict(c, now_secs()) {
            Verdict::Photo => {
                if let Some(p) = decode(c.bytes.clone().unwrap_or_default()).await {
                    return Fetched::Pic(p);
                }
            }
            Verdict::NoPhoto => return Fetched::NoPhoto,
            Verdict::AskServer => {}
        }
    }
    match mail::user_photo(h, addr).await {
        Ok(Some(bytes)) => {
            let Some(p) = decode(bytes.clone()).await else {
                // not a picture we can read: kept as "no photo", not asked every start
                if let Some(d) = disk {
                    write_disk(d.writer, addr.to_owned(), None);
                }
                return Fetched::NoPhoto;
            };
            if let Some(d) = disk {
                write_disk(d.writer, addr.to_owned(), Some(bytes));
            }
            Fetched::Pic(p)
        }
        Ok(None) => {
            if let Some(d) = disk {
                write_disk(d.writer, addr.to_owned(), None);
            }
            Fetched::NoPhoto
        }
        Err(e) => {
            // the first few in the log, so a refused route is seen; then quiet
            static SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            // the status only at info, the text of the server can be in the rest
            if SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 5 {
                tracing::info!("sender photo: {}", crate::actions::log_safe(&format!("{e:#}")));
            }
            tracing::debug!("sender photo: {e:#}");
            match cached.and_then(|c| c.bytes) {
                Some(b) => decode(b).await.map_or(Fetched::Failed, Fetched::Pic),
                None => Fetched::Failed,
            }
        }
    }
}

async fn read_disk(reader: Reader, addr: String) -> Option<store::CachedPhoto> {
    let got = tokio::task::spawn_blocking(move || {
        let mut conn = reader.conn.lock().map_err(|_| "photo cache poisoned".to_owned())?;
        let st = conn.get_or_insert_with(|| {
            reader
                .spec
                .open()
                .inspect_err(|e| tracing::debug!("photo cache: no reader: {e}"))
                .ok()
        });
        match st {
            Some(st) => st.get_photo(&addr, now_secs()).map_err(|e| e.to_string()),
            None => Ok(None),
        }
    })
    .await;
    match got {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            tracing::debug!("photo cache read: {e}");
            None
        }
        Err(e) => {
            tracing::debug!("photo cache read crashed: {e}");
            None
        }
    }
}

/// In the background, the photo shows already. A failed write only costs a request
/// on the next start.
fn write_disk(writer: Shared, addr: String, bytes: Option<Vec<u8>>) {
    if bytes.as_ref().is_some_and(|b| b.len() > store::MAX_PHOTO_BYTES) {
        return;
    }
    tokio::task::spawn_blocking(move || {
        let res = writer
            .lock()
            .map_err(|_| "store poisoned".to_owned())
            .and_then(|mut st| {
                st.put_photo(&addr, bytes.as_deref(), now_secs())
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = res {
            tracing::debug!("photo cache write: {e}");
        }
    });
}

/// Decoding a jpeg costs a few ms, not on the UI thread.
async fn decode(bytes: Vec<u8>) -> Option<Arc<Pic>> {
    tokio::task::spawn_blocking(move || to_pic(&bytes)).await.ok().flatten()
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
    if w > MAX_DECODE || h > MAX_DECODE {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    // a square from the middle, the circle crops it like outlook
    let side = img.width().min(img.height());
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    let mut square = img.crop_imm(x, y, side, side);
    // a big photo is kept small: 2000 of them in memory, and no avatar is bigger
    if side > MAX_SRC {
        square = square.resize_exact(MAX_SRC, MAX_SRC, image::imageops::FilterType::Triangle);
    }
    Some(Arc::new(Pic {
        src: square.to_rgba8(),
        sized: std::sync::Mutex::new(HashMap::new()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(w, h))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn a_photo_is_made_square_and_small() {
        let p = to_pic(&png(600, 400)).unwrap();
        assert_eq!(p.src.dimensions(), (MAX_SRC, MAX_SRC));
        let p = to_pic(&png(60, 40)).unwrap();
        assert_eq!(p.src.dimensions(), (40, 40));
        assert!(p.at(28).is_some());
    }

    #[test]
    fn huge_or_broken_is_no_photo() {
        assert!(to_pic(&png(MAX_DECODE + 1, 10)).is_none());
        assert!(to_pic(b"<html>proxy page</html>").is_none());
    }

    #[test]
    fn the_disk_row_is_fresh_or_not() {
        let row = |bytes: Option<Vec<u8>>, saved| store::CachedPhoto { bytes, saved };
        let now = 1_000_000_000;
        assert_eq!(verdict(&row(Some(vec![1]), now - 3600), now), Verdict::Photo);
        assert_eq!(verdict(&row(Some(vec![1]), now - DISK_FRESH), now), Verdict::AskServer);
        assert_eq!(verdict(&row(None, now - 3600), now), Verdict::NoPhoto);
        assert_eq!(verdict(&row(None, now - DISK_NONE_FRESH), now), Verdict::AskServer);
        // saved in the future: the clock went back
        assert_eq!(verdict(&row(Some(vec![1]), now + 60), now), Verdict::AskServer);
    }

    #[test]
    fn the_queue_asks_each_once_and_keeps_the_newest() {
        let mut p = Photos::default();
        for i in 0..MAX_QUEUE + 5 {
            p.push(format!("p{i}@x.com"));
        }
        assert_eq!(p.queue.len(), MAX_QUEUE);
        assert!(!p.queued.contains("p0@x.com"));
        assert!(!p.wants(&format!("p{}@x.com", MAX_QUEUE + 4)));
        let first = p.pop().unwrap();
        assert!(!p.queued.contains(&first));
    }

    #[test]
    fn an_other_account_drops_no_photo_and_running_answers() {
        let mut p = Photos::default();
        p.known.insert("a@x.com".into(), Photo::None);
        p.known.insert("b@x.com".into(), Photo::Asked);
        let g = p.generation;
        p.forget_disk();
        assert_ne!(p.generation, g);
        assert!(p.wants("a@x.com"));
        assert!(p.wants("b@x.com"));
    }

    #[test]
    fn initials_skip_the_brackets() {
        assert_eq!(initials("Bart Schelstraete (JSEB C)"), "BS");
        assert_eq!(initials("ITMS Service Desk Europe"), "IS");
        assert_eq!(initials("noreply@x.com"), "N");
        assert_eq!(initials(""), "");
    }
}
