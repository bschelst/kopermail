// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sums of the page column: which pages are in view, the zoom that fits.

use std::ops::Range;

/// space between two pages and around the column
pub(crate) const GAP: f32 = 12.;
pub(crate) const MIN_ZOOM: f32 = 0.25;
pub(crate) const MAX_ZOOM: f32 = 4.;
const STEP: f32 = 1.25;
/// "Fit width" goes no further then this, on a wide window a page got huge
const MAX_FIT: f32 = 1.5;

/// The pages that are (partly) in view; `top` is how far the column is scrolled
/// down, in px. An empty column gives 0..0.
pub(crate) fn visible(heights: &[f32], top: f32, view_h: f32) -> Range<usize> {
    let (top, bottom) = (top.max(0.), top.max(0.) + view_h.max(0.));
    let mut y = GAP;
    let mut first = None;
    let mut end = 0;
    for (i, h) in heights.iter().enumerate() {
        let (a, b) = (y, y + h.max(0.));
        if b >= top && a <= bottom {
            first.get_or_insert(i);
            end = i + 1;
        } else if a > bottom {
            break;
        }
        y = b + GAP;
    }
    match first {
        Some(f) => f..end,
        None => 0..0,
    }
}

/// The page shown as "page x": the one over the middle of the view.
pub(crate) fn current(heights: &[f32], top: f32, view_h: f32) -> usize {
    let mid = top.max(0.) + view_h.max(0.) / 2.;
    let mut y = GAP;
    for (i, h) in heights.iter().enumerate() {
        y += h.max(0.) + GAP;
        if y > mid {
            return i;
        }
    }
    heights.len().saturating_sub(1)
}

/// The zoom where the widest page fills the width of the view.
pub(crate) fn fit_width(widest_pt: f32, view_w: f32) -> f32 {
    if widest_pt <= 0. || !widest_pt.is_finite() {
        return 1.;
    }
    ((view_w - 2. * GAP) / widest_pt).clamp(0.1, MAX_FIT)
}

pub(crate) fn zoom_in(z: f32) -> f32 {
    (z * STEP).clamp(MIN_ZOOM, MAX_ZOOM)
}

pub(crate) fn zoom_out(z: f32) -> f32 {
    (z / STEP).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Is a texture drawn at `have` good enough for `want` (both px per point)?
pub(crate) fn sharp_enough(have: f32, want: f32) -> bool {
    have >= want * 0.9 && have <= want * 1.6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_pages_follow_the_scroll() {
        let h = [100., 100., 100., 100.];
        assert_eq!(visible(&h, 0., 150.), 0..2);
        // second page starts at 12+100+12 = 124
        assert_eq!(visible(&h, 130., 50.), 1..2);
        assert_eq!(visible(&h, 10_000., 100.), 0..0);
        assert_eq!(visible(&[], 0., 100.), 0..0);
        assert_eq!(visible(&h, -50., 1000.), 0..4);
    }

    #[test]
    fn current_page_is_the_one_in_the_middle() {
        let h = [100., 100., 100.];
        assert_eq!(current(&h, 0., 100.), 0);
        assert_eq!(current(&h, 120., 100.), 1);
        assert_eq!(current(&h, 5000., 100.), 2);
        assert_eq!(current(&[], 0., 100.), 0);
    }

    #[test]
    fn zoom_stays_in_range() {
        assert_eq!(fit_width(0., 800.), 1.);
        assert!((fit_width(595., 619.) - 1.).abs() < 0.01);
        // a wide window: not more then 150%
        assert_eq!(fit_width(595., 1400.), MAX_FIT);
        assert_eq!(zoom_in(MAX_ZOOM), MAX_ZOOM);
        assert_eq!(zoom_out(MIN_ZOOM), MIN_ZOOM);
        assert!(sharp_enough(2., 2.) && !sharp_enough(1., 2.) && !sharp_enough(4., 2.));
    }
}
