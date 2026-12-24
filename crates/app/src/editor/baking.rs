// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pictures of the text and the mail that is made ready in the background.

use super::*;

/// `part` in place of `a..b` of `doc`, as a new doc with the caret after it. None when
/// that range is not `was` anymore (typed in meanwhile).
/// The pictures in `a..b`, each on a line of its own, with an empty line before and
/// after so they never stick to the text around them. None when there are none.
pub(super) fn pictures_in(doc: &Doc, a: Pos, b: Pos) -> Option<Doc> {
    let (a, b) = order(a, b);
    let mut blocks = vec![richtext::Block::default()];
    for (bi, blk) in doc
        .blocks
        .iter()
        .enumerate()
        .take(b.block + 1)
        .skip(a.block)
    {
        let mut at = 0;
        for run in &blk.runs {
            let inside = (bi > a.block || at >= a.offset) && (bi < b.block || at < b.offset);
            if inside && run.style.image.is_some() {
                blocks.push(richtext::Block {
                    runs: vec![run.clone()],
                    ..Default::default()
                });
            }
            at += run.text.chars().count();
        }
    }
    if blocks.len() == 1 {
        return None;
    }
    blocks.push(richtext::Block::default());
    Some(Doc { blocks })
}

/// The doc without the pictures of `cids`, the rest stays as it is.
pub(super) fn without_pictures(doc: &Doc, cids: &[String]) -> Doc {
    Doc {
        blocks: doc
            .blocks
            .iter()
            .map(|b| richtext::Block {
                runs: b
                    .runs
                    .iter()
                    .filter(|r| r.style.image.as_ref().is_none_or(|c| !cids.contains(c)))
                    .cloned()
                    .collect(),
                ..b.clone()
            })
            .collect(),
    }
}

/// a bigger picture is not decoded for an effect, the same as in picfx
const MAX_SOURCE_PIXELS: u64 = 40_000_000;
/// Pixels read and written for the effects of one mail. A effect on a photo of 12
/// megapixel costs some 25 million, so 60 of them fit.
const MAX_BAKE_WORK: u64 = 1_500_000_000;

/// one picture with one effect, `w` x `h` css px
struct BakeJob {
    cid: String,
    fx: ImageFx,
    w: f32,
    h: f32,
}

/// The pictures of `doc` that need an effect drawn, each cid and effect once.
fn bake_jobs(doc: &Doc, pictures: &HashMap<String, Picture>, avail: f32) -> Vec<BakeJob> {
    let mut known = std::collections::HashSet::new();
    let mut jobs = Vec::new();
    for run in doc.blocks.iter().flat_map(|b| b.runs.iter()) {
        let (Some(cid), Some(fx)) = (&run.style.image, run.style.image_fx) else {
            continue;
        };
        let Some(p) = pictures.get(cid).filter(|_| fx.draws()) else {
            continue;
        };
        if known.insert((cid.clone(), fx)) {
            let (w, h) = picfx::image_size(p.width, p.height, Some(&fx), avail);
            let (w, h) = (w.round().max(1.), h.round().max(1.));
            jobs.push(BakeJob { cid: cid.clone(), fx, w, h });
        }
    }
    jobs
}

/// takes `n` from what is left, false (and nothing taken) when that is too much
fn spend(left: &mut u64, n: u64) -> bool {
    match left.checked_sub(n) {
        Some(rest) => {
            *left = rest;
            true
        }
        None => false,
    }
}

/// Draws the jobs, source by source: each one is decoded once and is gone before the next.
/// What is not in the answer could not be drawn or was over the `work` budget.
fn bake_all(
    jobs: Vec<BakeJob>,
    pictures: &HashMap<String, Picture>,
    mut work: u64,
) -> HashMap<(String, ImageFx), picfx::Baked> {
    let mut order: Vec<String> = Vec::new();
    let mut by_source: HashMap<String, Vec<BakeJob>> = HashMap::new();
    for j in jobs {
        if !by_source.contains_key(&j.cid) {
            order.push(j.cid.clone());
        }
        by_source.entry(j.cid.clone()).or_default().push(j);
    }
    let mut out = HashMap::new();
    for cid in order {
        let (Some(pic), Some(jobs)) = (pictures.get(&cid), by_source.remove(&cid)) else {
            continue;
        };
        let bytes = &pic.image.bytes;
        // only the header is read for the size
        let Some((sw, sh)) = picfx::oriented_size(bytes) else {
            continue;
        };
        let source = u64::from(sw) * u64::from(sh);
        if source > MAX_SOURCE_PIXELS {
            continue;
        }
        if !spend(&mut work, source) {
            tracing::warn!("too many big pictures with an effect in one mail");
            continue;
        }
        let Some(img) = decode_source(bytes) else {
            continue;
        };
        for j in jobs {
            let ratio = send_ratio(&img, j.w);
            let (bw, bh) = picfx::box_size(j.w, j.h, Some(&j.fx));
            // making it smaller reads the whole source again
            let cost = source.saturating_add((bw * ratio * bh * ratio) as u64);
            if !spend(&mut work, cost) {
                tracing::warn!("too many picture effects in one mail");
                continue;
            }
            if let Some(b) = bake_one(&img, &j) {
                out.insert((j.cid, j.fx), b);
            }
        }
    }
    out
}

/// pixels per css px in the sent picture
fn send_ratio(img: &image::DynamicImage, w: f32) -> f32 {
    (img.width() as f32 / w).clamp(1., picfx::SEND_RATIO)
}

/// The pixels with the exif turn done, the baked file has no exif anymore.
fn decode_source(bytes: &[u8]) -> Option<image::DynamicImage> {
    use image::ImageDecoder as _;
    let mut d = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let turn = d
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(d).ok()?;
    img.apply_orientation(turn);
    Some(img)
}

/// `picfx::bake_bytes` for a source that is decoded already, the result is the same file
/// (there is a test on that).
fn bake_one(img: &image::DynamicImage, j: &BakeJob) -> Option<picfx::Baked> {
    use image::{DynamicImage, ImageFormat, imageops::FilterType};
    let ratio = send_ratio(img, j.w);
    let (tw, th) = (
        (j.w * ratio).round().max(1.) as u32,
        (j.h * ratio).round().max(1.) as u32,
    );
    let src = if (tw, th) == (img.width(), img.height()) {
        img.to_rgba8()
    } else {
        img.resize_exact(tw, th, FilterType::CatmullRom).to_rgba8()
    };
    let out = picfx::bake(&src, &j.fx, ratio);
    let (bw, bh) = picfx::box_size(j.w, j.h, Some(&j.fx));
    let css = (bw.round().max(1.) as u32, bh.round().max(1.) as u32);
    let (width, height) = out.dimensions();
    let mut bytes = Vec::new();
    // see-through edges need a png, a photo with only a frame stays a jpeg
    let png = j.fx.shadow || j.fx.rounded || img.color().has_alpha();
    let encoded = if png {
        out.write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
    } else {
        let rgb = DynamicImage::ImageRgba8(out).to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90).encode_image(&rgb)
    };
    encoded.ok()?;
    let (ext, content_type) = if png {
        ("png", "image/png")
    } else {
        ("jpg", "image/jpeg")
    };
    Some(picfx::Baked {
        bytes,
        ext,
        content_type,
        width,
        height,
        css,
    })
}

/// See `RichEditor::bake_input`, `avail` is the text width.
pub fn bake_doc(doc: &Doc, pictures: &HashMap<String, Picture>, avail: f32) -> BakedMail {
    bake_doc_within(doc, pictures, avail, MAX_BAKE_WORK)
}

fn bake_doc_within(
    doc: &Doc,
    pictures: &HashMap<String, Picture>,
    avail: f32,
    work: u64,
) -> BakedMail {
    let mut drawn = bake_all(bake_jobs(doc, pictures, avail), pictures, work);
    let mut doc = doc.clone();
    let mut done: HashMap<(String, ImageFx), String> = HashMap::new();
    let mut sizes: HashMap<(String, ImageFx), (u32, u32)> = HashMap::new();
    let mut files = Vec::new();
    let mut failed = 0;
    for run in doc.blocks.iter_mut().flat_map(|b| b.runs.iter_mut()) {
        let (Some(cid), Some(fx)) = (run.style.image.clone(), run.style.image_fx) else {
            continue;
        };
        if let Some(new) = done.get(&(cid.clone(), fx)) {
            run.style.image = Some(new.clone());
            continue;
        }
        let Some((w, h)) = pictures
            .get(&cid)
            .map(|p| picfx::image_size(p.width, p.height, Some(&fx), avail))
        else {
            continue;
        };
        let (w, h) = (w.round().max(1.), h.round().max(1.));
        match drawn.remove(&(cid.clone(), fx)) {
            Some(b) => {
                // its own id: the same picture can be in the text twice, once plain
                let new = baked_cid(&cid, files.len() + 1);
                sizes.insert((new.clone(), fx), b.css);
                done.insert((cid.clone(), fx), new.clone());
                run.style.image = Some(new.clone());
                files.push((new, cid, b));
            }
            None => {
                // only a size, or it could not be drawn: the original at that size
                if fx.draws() {
                    failed += 1;
                    tracing::warn!("picture effect could not be drawn, the original goes out");
                }
                sizes.insert((cid, fx), (w as u32, h as u32));
            }
        }
    }
    let size = |cid: &str, fx: Option<&ImageFx>| sizes.get(&(cid.to_owned(), *fx?)).copied();
    let html = richtext::to_html_with(&doc, &size, false);
    let used = doc
        .blocks
        .iter()
        .flat_map(|b| b.runs.iter())
        .filter_map(|r| r.style.image.clone())
        .collect();
    BakedMail {
        html,
        files,
        used,
        failed,
    }
}

/// cid of a baked copy: short and safe, whatever the original cid looks like
fn baked_cid(cid: &str, n: usize) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cid.hash(&mut h);
    format!("fx{n}.{:016x}@kopermail", h.finish())
}

/// The text as it goes out, see `bake_input`.
pub struct BakedMail {
    pub html: String,
    /// new cid, cid of the original, the picture with its effect
    pub files: Vec<(String, String, picfx::Baked)>,
    /// cids in the html, an original that is not in there anymore stays home
    pub used: std::collections::HashSet<String>,
    /// pictures whose effect could not be drawn, they go as the original
    pub failed: usize,
}

impl RichEditor {
    /// What `bake_doc` needs for the text as it is sent: a picture with an effect gets it
    /// drawn in, as a new inline file. A copy, so it can be baked in the background. The
    /// originals stay here, a change later starts from them again.
    pub fn bake_input(&self) -> (Doc, HashMap<String, Picture>, f32) {
        (self.doc.clone(), self.pictures.clone(), self.text_width())
    }

    pub fn add_picture(&mut self, cid: &str, picture: Picture) {
        self.pictures.insert(cid.to_owned(), picture);
        // a picture that comes later (the quote of a reply or forward) changes no text,
        // the kept layout of its block still had the grey box: lay out again
        self.version += 1;
        self.cache.borrow_mut().memo = Default::default();
    }

    /// Pictures that never came (a web picture of a quote that could not be fetched)
    /// out of the text, no undo step: for the user they were never there.
    pub fn drop_pictures(&mut self, cids: &[String], cx: &mut Context<Self>) {
        if cids.is_empty() {
            return;
        }
        self.doc = without_pictures(&self.doc, cids);
        self.changed(cx);
    }

    /// Pictures out of the store too, after `drop_pictures` of ones that were never sent.
    pub fn forget_pictures(&mut self, cids: &[String]) {
        for c in cids {
            self.pictures.remove(c);
        }
    }

    /// cids of the pictures still in the text, the others can go from the attachments
    pub fn picture_ids(&self) -> Vec<String> {
        self.doc
            .blocks
            .iter()
            .flat_map(|b| b.runs.iter())
            .filter_map(|r| r.style.image.clone())
            .collect()
    }

    /// The picture when that alone is selected: where it starts, its id and format.
    pub fn selected_picture(&self) -> Option<(Pos, String, Option<ImageFx>)> {
        let (a, b) = self.selection();
        if a.block != b.block || b.offset != a.offset + IMAGE_CHAR.len_utf8() {
            return None;
        }
        let (cid, fx) = self.doc.picture_at(a)?;
        Some((a, cid, fx))
    }

    /// New look for the selected picture, one undo step.
    pub fn set_picture_fx(&mut self, fx: ImageFx, cx: &mut Context<Self>) {
        let Some((at, _, old)) = self.selected_picture() else {
            return;
        };
        let new = (!fx.is_plain()).then_some(fx);
        if old != new {
            self.edit(EditKind::Other, cx, |e| {
                e.doc.set_picture_fx(at, new);
            });
        }
    }

    /// Picture at `at` selected, like a click on it.
    pub fn select_picture(&mut self, at: Pos, cx: &mut Context<Self>) {
        if self.doc.picture_at(at).is_none() {
            return;
        }
        self.anchor = at;
        self.head = Pos::new(at.block, at.offset + IMAGE_CHAR.len_utf8());
        self.pending = None;
        self.goal_x = None;
        self.marked = None;
        self.last_edit = None;
        cx.notify();
    }

    /// The display size of a picture: the size it gets in the editor at this width.
    pub fn picture_size(&self, cid: &str, fx: Option<&ImageFx>) -> Option<(f32, f32)> {
        let pic = self.pictures.get(cid)?;
        Some(picfx::image_size(
            pic.width,
            pic.height,
            fx,
            self.text_width(),
        ))
    }

    /// width for the text at the last paint, a sane mail width before that
    pub(super) fn text_width(&self) -> f32 {
        let width = f32::from(self.cache.borrow().width);
        if width > 0. {
            width - 2. * layout::PAD
        } else {
            600.
        }
    }

    /// Draws the effects of these pictures in the background, the editor shows them when
    /// they are done. Until then the plain picture is there.
    pub(crate) fn bake_missing(&mut self, keys: Vec<BakeKey>, cx: &mut Context<Self>) {
        self.baked.borrow_mut().begin();
        for key in keys {
            if self.baked.borrow_mut().want(key.clone()) {
                self.start_bake(key, cx);
            }
        }
        if self.baked.borrow_mut().look_again() {
            // this runs in the paint, a notify there is lost
            let id = cx.entity_id();
            cx.defer(move |cx| cx.notify(id));
        }
    }

    /// One job, `want` said yes. When it is done the last size asked meanwhile goes next.
    fn start_bake(&mut self, key: BakeKey, cx: &mut Context<Self>) {
        let Some(pic) = self.pictures.get(&key.0) else {
            // picture gone: mark it so the next one of that cid can run
            let next = self.baked.borrow_mut().finish(key, None);
            if let Some(next) = next {
                self.start_bake(next, cx);
            }
            return;
        };
        tracing::debug!(
            jobs = self.baked.borrow().jobs,
            w = key.2,
            "picture effect bake job"
        );
        let bytes = pic.image.bytes.clone();
        let (_, fx, w, h) = key.clone();
        let job = cx.background_executor().spawn(async move {
            picfx::bake_bytes(&bytes, &fx, w as f32, h as f32, picfx::SEND_RATIO)
        });
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let pic = match out {
                Some(b) => {
                    let format = if b.content_type == "image/png" {
                        gpui::ImageFormat::Png
                    } else {
                        gpui::ImageFormat::Jpeg
                    };
                    Some(Picture {
                        image: std::sync::Arc::new(gpui::Image::from_bytes(format, b.bytes)),
                        width: b.width as f32,
                        height: b.height as f32,
                    })
                }
                None => {
                    tracing::debug!("picture effect could not be drawn, the plain one shows");
                    None
                }
            };
            let _ = this.update(cx, |e, cx| {
                let next = e.baked.borrow_mut().finish(key, pic);
                if let Some(next) = next {
                    e.start_bake(next, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Width and height in pixels of a picture file, None when it is not here.
    pub fn picture_pixels(&self, cid: &str) -> Option<(u32, u32)> {
        let p = self.pictures.get(cid)?;
        Some((p.width.round() as u32, p.height.round() as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32, alpha: u8) -> Picture {
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x * 2) as u8, (y * 2) as u8, 90, alpha])
        });
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        Picture {
            image: std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
            width: w as f32,
            height: h as f32,
        }
    }

    fn effects() -> [ImageFx; 2] {
        let plain = ImageFx::default();
        [
            ImageFx { shadow: true, scale: 50, ..plain },
            ImageFx { bevel: true, ..plain },
        ]
    }

    /// p1 with a shadow, p2 with a shadow, p1 with a frame
    fn sample() -> (Doc, HashMap<String, Picture>) {
        let [shadow, frame] = effects();
        let mut doc = Doc::new();
        let b = doc.insert_image(Pos::default(), "p1");
        let c = doc.insert_image(b, "p2");
        doc.insert_image(c, "p1");
        doc.set_picture_fx(Pos::default(), Some(shadow));
        doc.set_picture_fx(b, Some(shadow));
        doc.set_picture_fx(c, Some(frame));
        let pictures = HashMap::from([
            ("p1".to_owned(), picture(200, 100, 255)),
            ("p2".to_owned(), picture(40, 30, 128)),
        ]);
        (doc, pictures)
    }

    #[test]
    fn one_decode_gives_the_same_files_in_text_order() {
        let (doc, pictures) = sample();
        let [shadow, frame] = effects();
        let mail = bake_doc(&doc, &pictures, 600.);
        assert_eq!(mail.failed, 0);
        let from: Vec<&str> = mail.files.iter().map(|(_, c, _)| c.as_str()).collect();
        assert_eq!(from, ["p1", "p2", "p1"]);
        for ((_, cid, b), fx) in mail.files.iter().zip([shadow, shadow, frame]) {
            let p = &pictures[cid];
            let (w, h) = picfx::image_size(p.width, p.height, Some(&fx), 600.);
            let (w, h) = (w.round(), h.round());
            let want = picfx::bake_bytes(&p.image.bytes, &fx, w, h, picfx::SEND_RATIO).unwrap();
            assert_eq!((b.css, b.ext, b.content_type), (want.css, want.ext, want.content_type));
            assert_eq!((b.width, b.height), (want.width, want.height));
            assert!(b.bytes == want.bytes, "{cid} differs from the preview");
        }
    }

    #[test]
    fn over_the_work_budget_is_counted_as_failed() {
        let (doc, pictures) = sample();
        let mail = bake_doc_within(&doc, &pictures, 600., 0);
        assert_eq!((mail.files.len(), mail.failed), (0, 3));
        assert!(mail.used.contains("p1") && mail.used.contains("p2"));
        // enough to decode the small one and draw it, not for the big one
        let mail = bake_doc_within(&doc, &pictures, 600., 10_000);
        let from: Vec<&str> = mail.files.iter().map(|(_, c, _)| c.as_str()).collect();
        assert_eq!((from, mail.failed), (vec!["p2"], 2));
    }
}
