// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The PDF itself, only used on the render thread (the parsed file is not Send).

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use crate::limits::{self, Failure};
use crate::worker::Bitmap;

pub(crate) struct Doc {
    pdf: Pdf,
}

impl Doc {
    pub(crate) fn open(bytes: Vec<u8>) -> Result<Self, Failure> {
        limits::check_pdf(&bytes)?;
        let pdf = Pdf::new(bytes).map_err(|e| match e {
            LoadPdfError::Decryption(_) => Failure::Locked,
            LoadPdfError::Invalid => Failure::Damaged,
        })?;
        if pdf.pages().is_empty() {
            return Err(Failure::NoPages);
        }
        Ok(Self { pdf })
    }

    pub(crate) fn total(&self) -> usize {
        self.pdf.pages().len()
    }

    /// sizes in points of the pages that are shown, rotation done. A page with a size
    /// out of range makes the file damaged.
    pub(crate) fn sizes(&self) -> Result<Vec<(f32, f32)>, Failure> {
        self.pdf
            .pages()
            .iter()
            .take(limits::MAX_PAGES)
            .map(|p| {
                let (w, h) = p.render_dimensions();
                if limits::raw_size_ok(w, h) {
                    Ok(limits::clean_size(w, h))
                } else {
                    Err(Failure::Damaged)
                }
            })
            .collect()
    }

    pub(crate) fn render(&self, page: usize, scale: f32) -> Result<Bitmap, Failure> {
        if page >= limits::MAX_PAGES {
            return Err(Failure::NoPages);
        }
        let pages = self.pdf.pages();
        let p = pages.get(page).ok_or(Failure::NoPages)?;
        let (w, h) = p.render_dimensions();
        // the size drawn is the raw one times the scale: it must be sane itself
        if !limits::raw_size_ok(w, h) {
            return Err(Failure::Damaged);
        }
        let s = limits::safe_scale((w, h), scale);
        // a fresh cache per page: memory goes back after every page
        let cache = RenderCache::new();
        let settings = PixmapSettings { x_scale: s, y_scale: s, bg_color: WHITE };
        let pix = hayro::render(p, &cache, &InterpreterSettings::default(), &RenderSettings::default(), &settings);
        let (bw, bh) = (u32::from(pix.width()), u32::from(pix.height()));
        if bw == 0 || bh == 0 {
            return Err(Failure::Damaged);
        }
        Ok(Bitmap { width: bw, height: bh, rgba: pix.data_as_u8_slice().to_vec() })
    }
}
