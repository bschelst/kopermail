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

/// See `RichEditor::bake_input`, `avail` is the text width.
pub fn bake_doc(doc: &Doc, pictures: &HashMap<String, Picture>, avail: f32) -> BakedMail {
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
        let baked = pictures
            .get(&cid)
            .and_then(|pic| picfx::bake_bytes(&pic.image.bytes, &fx, w, h, picfx::SEND_RATIO));
        match baked {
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
        for key in keys {
            if self.baked.borrow_mut().want(key.clone()) {
                self.start_bake(key, cx);
            }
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
