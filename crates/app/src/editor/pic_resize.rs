// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pull a corner of the selected picture to make it smaller or bigger, like outlook.
//! The size is kept as the percentage of the picture (ImageFx.scale), the whole pull is
//! one undo step.

use gpui::{Context, CursorStyle, Pixels, Point, px};
use richtext::{ImageFx, MIN_SCALE, Pos};

use super::{RichEditor, Snapshot, picfx};

/// half the size of the spot around a corner that grabs it, a bit more than the handle
const GRAB: f32 = 7.;
/// a picture is never pulled smaller then this
const MIN_WIDTH: f32 = 24.;
/// the frame is painted this much outside the picture, see element.rs paint_picked
const FRAME_OUT: f32 = 2.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    /// the left corners make the picture bigger when pulled to the left
    fn grows_left(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::BottomLeft)
    }

    pub(crate) fn cursor(self) -> CursorStyle {
        match self {
            Corner::TopLeft | Corner::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            Corner::TopRight | Corner::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
        }
    }
}

/// The four handle points of a picture box (x, y, w, h), in the same space as the box.
pub(crate) fn corners(
    (x, y, w, h): (Pixels, Pixels, Pixels, Pixels),
) -> [(Corner, Point<Pixels>); 4] {
    let o = px(FRAME_OUT);
    let (l, t, r, b) = (x - o, y - o, x + w + o, y + h + o);
    [
        (Corner::TopLeft, Point::new(l, t)),
        (Corner::TopRight, Point::new(r, t)),
        (Corner::BottomLeft, Point::new(l, b)),
        (Corner::BottomRight, Point::new(r, b)),
    ]
}

/// Half the size of the grab spot, for the hitboxes in element.rs.
pub(crate) fn grab() -> Pixels {
    px(GRAB)
}

/// The corner under `p`, None when the point is not on a handle.
pub(crate) fn corner_at(
    pic_box: (Pixels, Pixels, Pixels, Pixels),
    p: Point<Pixels>,
) -> Option<Corner> {
    corners(pic_box).into_iter().find_map(|(c, at)| {
        let near = (p.x - at.x).abs() <= px(GRAB) && (p.y - at.y).abs() <= px(GRAB);
        near.then_some(c)
    })
}

/// The percentage for a picture shown `target` wide. `nat_w` is its real width, `fit_w`
/// the width it gets at 100% (smaller when the text is small or the picture high).
/// Shown width is min(nat_w * pct / 100, fit_w), so this is just the inverse; pulled
/// to the full width it goes back to plain 100%.
pub(crate) fn scale_for(target: f32, nat_w: f32, fit_w: f32) -> u8 {
    if !target.is_finite() || nat_w <= 0. || fit_w <= 0. {
        return 100;
    }
    if target >= fit_w - 0.5 {
        return 100;
    }
    let pct = (target.max(MIN_WIDTH) * 100. / nat_w).round();
    // the cast is save, the value is clamped first
    pct.clamp(f32::from(MIN_SCALE), 100.) as u8
}

/// A corner pull that is going on.
pub(super) struct PicResize {
    at: Pos,
    corner: Corner,
    start_x: Pixels,
    /// the width of the picture itself when the pull started
    start_w: f32,
    nat_w: f32,
    fit_w: f32,
    base: ImageFx,
    /// the text before the pull, goes on the undo list at the first real change
    before: Option<Snapshot>,
}

impl RichEditor {
    /// The box of the selected picture in window space and where it starts.
    fn picked_box(&self) -> Option<(Pos, (Pixels, Pixels, Pixels, Pixels))> {
        let (at, _, _) = self.selected_picture()?;
        let cache = self.cache.borrow();
        let o = cache.origin;
        let (x, y, w, h) = cache.layout.as_ref()?.picture_box(at)?;
        Some((at, (x + o.x, y + o.y, w, h)))
    }

    /// A press on a handle of the selected picture starts a pull, true when it did.
    pub(super) fn start_pic_resize(&mut self, at: Point<Pixels>) -> bool {
        let Some((pos, pic_box)) = self.picked_box() else {
            return false;
        };
        let Some(corner) = corner_at(pic_box, at) else {
            return false;
        };
        let Some((_, cid, fx)) = self.selected_picture() else {
            return false;
        };
        let Some(pic) = self.pictures.get(&cid) else {
            return false;
        };
        let base = fx.unwrap_or_default();
        let full = ImageFx { scale: 100, ..base };
        let avail = self.text_width();
        let (start_w, _) = picfx::image_size(pic.width, pic.height, Some(&base), avail);
        let (fit_w, _) = picfx::image_size(pic.width, pic.height, Some(&full), avail);
        self.resize = Some(PicResize {
            at: pos,
            corner,
            start_x: at.x,
            start_w,
            nat_w: pic.width,
            fit_w,
            base,
            before: Some(self.snapshot()),
        });
        true
    }

    pub(crate) fn is_resizing(&self) -> bool {
        self.resize.is_some()
    }

    /// The pull follows the mouse: the picture gets the size for the new width.
    pub(super) fn resize_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(r) = self.resize.as_mut() else {
            return;
        };
        let dx = f32::from(at.x - r.start_x);
        let dx = if r.corner.grows_left() { -dx } else { dx };
        let scale = scale_for(r.start_w + dx, r.nat_w, r.fit_w);
        let fx = ImageFx { scale, ..r.base };
        let new = (!fx.is_plain()).then_some(fx);
        let pos = r.at;
        if self.doc.picture_at(pos).map(|(_, f)| f) == Some(new) {
            return;
        }
        // first real change: the text before the pull is the undo step
        if let Some(before) = r.before.take() {
            self.history.push(before);
            self.history.redo.clear();
            self.last_edit = None;
        }
        self.doc.set_picture_fx(pos, new);
        self.changed(cx);
    }

    /// The button went up, the pull is done.
    pub(super) fn end_resize(&mut self, cx: &mut Context<Self>) {
        if self.resize.take().is_some() {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulled_to_full_width_is_plain_again() {
        assert_eq!(scale_for(600., 1920., 600.), 100);
        assert_eq!(scale_for(900., 1920., 600.), 100);
    }

    #[test]
    fn half_the_shown_width_of_a_big_picture() {
        // 1920 wide, shown 600: 300 is 15.6% of the real picture
        assert_eq!(scale_for(300., 1920., 600.), 16);
        assert_eq!(scale_for(200., 400., 400.), 50);
    }

    #[test]
    fn never_smaller_then_the_least_width_or_nonsense() {
        assert_eq!(scale_for(-50., 400., 400.), 6);
        assert_eq!(scale_for(1., 8000., 600.), 1);
        assert_eq!(scale_for(f32::NAN, 400., 400.), 100);
        assert_eq!(scale_for(100., 0., 400.), 100);
    }

    #[test]
    fn handles_are_found_on_the_frame_corners() {
        let b = (px(10.), px(20.), px(100.), px(50.));
        assert_eq!(corner_at(b, Point::new(px(112.), px(72.))), Some(Corner::BottomRight));
        assert_eq!(corner_at(b, Point::new(px(8.), px(18.))), Some(Corner::TopLeft));
        assert_eq!(corner_at(b, Point::new(px(60.), px(45.))), None);
        assert!(Corner::BottomLeft.grows_left() && !Corner::TopRight.grows_left());
    }
}
