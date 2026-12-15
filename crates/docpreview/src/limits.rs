// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The limits of a preview and why one is refused.

use std::fmt;
use std::time::Duration;

/// a PDF bigger then this is not opened here
pub const MAX_PDF_BYTES: usize = 50 * 1024 * 1024;
/// a text file bigger then this is not fetched for a preview (only the start shows)
pub const MAX_TEXT_FILE: usize = 16 * 1024 * 1024;
/// only the first pages are shown
pub const MAX_PAGES: usize = 500;
/// one page bitmap is at most this many pixels (4 bytes each)
pub const MAX_PIXELS: f32 = 12_000_000.;
/// and at most this wide or high
pub const MAX_SIDE: f32 = 8000.;
/// page sizes in points are kept in this range (a hostile file can say 0 or 1e30)
const MIN_PAGE_PT: f32 = 1.;
const MAX_PAGE_PT: f32 = 14_400.;
/// zoom (1.0 = 72 dpi) range
pub const MIN_SCALE: f32 = 0.05;
pub const MAX_SCALE: f32 = 8.;
/// time to open a file and to draw one page
pub const OPEN_WAIT: Duration = Duration::from_secs(10);
pub const PAGE_WAIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    TooBig(usize),
    NotPdf,
    Locked,
    Damaged,
    NoPages,
    TooSlow,
    /// the render thread is gone (stopped after an earlier failure)
    Gone,
    Binary,
    TextTooBig(usize),
    /// no docx or odt we can read
    NotDocument,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooBig(n) => write!(
                f,
                "This file is too big to show here ({} MB, the limit is {} MB)",
                n.div_ceil(1024 * 1024),
                MAX_PDF_BYTES / (1024 * 1024)
            ),
            Self::NotPdf => f.write_str("This is no PDF file"),
            Self::Locked => f.write_str("This PDF has a password, it can't be shown here"),
            Self::Damaged => f.write_str("This PDF can't be shown here"),
            Self::NoPages => f.write_str("This PDF has no pages"),
            Self::TooSlow => f.write_str("This PDF takes too long to show here"),
            Self::Gone => f.write_str("The preview stopped"),
            Self::Binary => f.write_str("This file is no plain text"),
            Self::NotDocument => f.write_str("This document can't be shown here, open it with its program"),
            Self::TextTooBig(n) => write!(
                f,
                "This file is too big to show here ({} MB, the limit is {} MB)",
                n.div_ceil(1024 * 1024),
                MAX_TEXT_FILE / (1024 * 1024)
            ),
        }
    }
}

impl std::error::Error for Failure {}

/// Before any parsing: not too big, and a PDF header near the start.
pub fn check_pdf(bytes: &[u8]) -> Result<(), Failure> {
    if bytes.len() > MAX_PDF_BYTES {
        return Err(Failure::TooBig(bytes.len()));
    }
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return Err(Failure::NotPdf);
    }
    Ok(())
}

/// Is the size the file gives for a page usable as it is? A page of 0, 1e30 or NaN
/// points is refused before any drawing, clean_size is only for the layout.
pub fn raw_size_ok(w: f32, h: f32) -> bool {
    let ok = |v: f32| v.is_finite() && (MIN_PAGE_PT..=MAX_PAGE_PT).contains(&v);
    ok(w) && ok(h)
}

/// A page size in points that is sane, whatever the file said.
pub fn clean_size(w: f32, h: f32) -> (f32, f32) {
    let fix = |v: f32| if v.is_finite() { v.abs().clamp(MIN_PAGE_PT, MAX_PAGE_PT) } else { 612. };
    (fix(w), fix(h))
}

/// The scale a page is really drawn at: the wanted one, but the bitmap stays under
/// MAX_SIDE and MAX_PIXELS.
pub fn safe_scale(page: (f32, f32), wanted: f32) -> f32 {
    let (w, h) = clean_size(page.0, page.1);
    let mut s = if wanted.is_finite() { wanted.clamp(MIN_SCALE, MAX_SCALE) } else { 1. };
    s = s.min(MAX_SIDE / w).min(MAX_SIDE / h);
    let px = w * s * h * s;
    if px > MAX_PIXELS {
        s = (MAX_PIXELS / (w * h)).sqrt();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_check_comes_first() {
        let big = vec![b' '; MAX_PDF_BYTES + 1];
        assert_eq!(check_pdf(&big), Err(Failure::TooBig(MAX_PDF_BYTES + 1)));
        assert_eq!(check_pdf(b"hello"), Err(Failure::NotPdf));
        assert_eq!(check_pdf(b""), Err(Failure::NotPdf));
        assert_eq!(check_pdf(b"\xEF\xBB\xBF%PDF-1.7\n"), Ok(()));
        assert!(Failure::TooBig(60 * 1024 * 1024).to_string().contains("60 MB"));
        assert!(Failure::TextTooBig(20 * 1024 * 1024).to_string().contains("limit is 16 MB"));
    }

    #[test]
    fn odd_page_sizes_are_tamed() {
        assert_eq!(clean_size(0., -5.), (1., 5.));
        assert_eq!(clean_size(f32::NAN, f32::INFINITY), (612., 612.));
        assert_eq!(clean_size(1e30, 595.), (14_400., 595.));
    }

    #[test]
    fn raw_sizes_out_of_range_are_refused() {
        assert!(raw_size_ok(595., 842.));
        assert!(raw_size_ok(MIN_PAGE_PT, MAX_PAGE_PT));
        assert!(!raw_size_ok(0., 842.));
        assert!(!raw_size_ok(-595., 842.));
        assert!(!raw_size_ok(595., 1e30));
        assert!(!raw_size_ok(f32::NAN, 842.));
        assert!(!raw_size_ok(595., f32::INFINITY));
    }

    #[test]
    fn the_bitmap_stays_under_the_caps() {
        // a4 at 2x is fine as asked
        assert_eq!(safe_scale((595., 842.), 2.), 2.);
        // a huge page or zoom is cut
        for (page, want) in [((14_400., 14_400.), 8.), ((612., 792.), 100.), ((1e9, 1e9), 1.), ((10., 14_400.), 8.)] {
            let s = safe_scale(page, want);
            let (w, h) = clean_size(page.0, page.1);
            assert!(w * s <= MAX_SIDE + 1. && h * s <= MAX_SIDE + 1., "{page:?} {s}");
            assert!(w * s * h * s <= MAX_PIXELS * 1.01, "{page:?} {s}");
        }
        assert_eq!(safe_scale((612., 792.), f32::NAN), 1.);
        assert_eq!(safe_scale((612., 792.), 0.), MIN_SCALE);
    }
}
