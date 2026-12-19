// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Where things go in the new file. The writer only appends: a bump pointer per AMap
//! section, so every AMap ([MS-PST] 2.2.2.7.2) is "all allocated up to here".
//! Each section starts with its own map pages, nothing crosses into the next section.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};

use crate::error::{Error, Result};

/// the first AMap ([MS-PST] 2.2.2.7.2)
pub(crate) const FIRST_AMAP: u64 = 0x4400;
/// bytes one AMap covers: 496 bytes of bits, one bit per 64 bytes
pub(crate) const SECTION: u64 = 496 * 8 * 64;
pub(crate) const PAGE: u64 = 512;
/// a write buffer is flushed when it gets this big
const FLUSH_AT: usize = 4 << 20;

/// The map pages that start section `n`: AMap always, PMap every 8 sections, FMap at
/// 128 and every 496 after, FPMap at 8192 and every 31744 after.
pub(crate) fn map_pages(n: u64) -> MapPages {
    MapPages {
        pmap: n.is_multiple_of(8),
        fmap: n >= 128 && (n - 128).is_multiple_of(496),
        fpmap: n >= 8192 && (n - 8192).is_multiple_of(31744),
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MapPages {
    pub(crate) pmap: bool,
    pub(crate) fmap: bool,
    pub(crate) fpmap: bool,
}

impl MapPages {
    pub(crate) fn count(self) -> u64 {
        1 + u64::from(self.pmap) + u64::from(self.fmap) + u64::from(self.fpmap)
    }
}

pub(crate) fn section_start(n: u64) -> u64 {
    FIRST_AMAP + n * SECTION
}

/// The section a file offset falls in (offsets from the first AMap on).
pub(crate) fn section_of(at: u64) -> u64 {
    (at - FIRST_AMAP) / SECTION
}

/// First byte after the map pages of the section `at` is in.
fn first_free(at: u64) -> u64 {
    let n = section_of(at);
    section_start(n) + map_pages(n).count() * PAGE
}

pub(crate) struct Space {
    file: File,
    /// next free byte
    pos: u64,
    /// the AMap bits of every section so far, one bit per 64 bytes, first slot in
    /// the high bit of byte 0 (same order as the cell bits of a table)
    bitmaps: Vec<Vec<u8>>,
    /// pending bytes and where they start
    buf: Vec<u8>,
    buf_at: u64,
}

impl Space {
    pub(crate) fn new(file: File) -> Space {
        let pos = first_free(FIRST_AMAP);
        let mut s = Space { file, pos, bitmaps: Vec::new(), buf: Vec::new(), buf_at: pos };
        s.open_sections(0);
        s
    }

    pub(crate) fn bitmaps(&self) -> &[Vec<u8>] {
        &self.bitmaps
    }

    /// Bitmaps up to section `n`, each with its own map pages marked.
    fn open_sections(&mut self, n: u64) {
        while self.bitmaps.len() as u64 <= n {
            let k = self.bitmaps.len() as u64;
            self.bitmaps.push(vec![0u8; 496]);
            self.mark(section_start(k), map_pages(k).count() * PAGE);
        }
    }

    fn mark(&mut self, at: u64, size: u64) {
        let n = section_of(at);
        let start = section_start(n);
        let bits = &mut self.bitmaps[n as usize];
        for slot in (at - start) / 64..(at + size - start).div_ceil(64) {
            bits[(slot / 8) as usize] |= 0x80 >> (slot % 8);
        }
    }

    /// Room for `size` bytes aligned to `align`, in one section, never on its map pages.
    pub(crate) fn alloc(&mut self, size: u64, align: u64) -> Result<u64> {
        if size == 0 || size > SECTION / 2 {
            return Err(Error::Invalid("allocation size"));
        }
        let place = |p: u64| first_free(p).max(p).div_ceil(align) * align;
        let mut at = place(self.pos.div_ceil(align) * align);
        if at + size > section_start(section_of(at) + 1) {
            at = place(section_start(section_of(at) + 1));
        }
        self.open_sections(section_of(at));
        self.mark(at, size);
        self.pos = at + size;
        Ok(at)
    }

    /// Writes bytes allocated before. Writes in order go in one buffer.
    pub(crate) fn write(&mut self, at: u64, bytes: &[u8]) -> Result<()> {
        let end = self.buf_at + self.buf.len() as u64;
        if at < end || at > end + SECTION {
            self.flush()?;
            self.buf_at = at;
        } else if at > end {
            // a gap (alignment or the next section): zeros in between
            self.buf.resize(self.buf.len() + (at - end) as usize, 0);
        }
        self.buf.extend_from_slice(bytes);
        if self.buf.len() >= FLUSH_AT {
            self.flush()?;
        }
        Ok(())
    }

    pub(crate) fn flush(&mut self) -> Result<()> {
        if !self.buf.is_empty() {
            self.file.seek(SeekFrom::Start(self.buf_at))?;
            self.file.write_all(&self.buf)?;
            self.buf_at += self.buf.len() as u64;
            self.buf.clear();
        }
        Ok(())
    }

    /// Writes outside the normal order (map pages, header), right away.
    pub(crate) fn write_now(&mut self, at: u64, bytes: &[u8]) -> Result<()> {
        self.flush()?;
        self.file.seek(SeekFrom::Start(at))?;
        self.file.write_all(bytes)?;
        Ok(())
    }

    /// The end of the file: the end of the last section.
    pub(crate) fn close_sections(&mut self) -> Result<u64> {
        self.flush()?;
        Ok(section_start(self.bitmaps.len() as u64))
    }

    pub(crate) fn finish(mut self, eof: u64) -> Result<()> {
        self.flush()?;
        self.file.set_len(eof)?;
        self.file.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_page_intervals() {
        assert_eq!(map_pages(0).count(), 2);
        assert_eq!(map_pages(1).count(), 1);
        assert_eq!(map_pages(8).count(), 2);
        assert_eq!(map_pages(128).count(), 3);
        assert_eq!(map_pages(624).count(), 3);
        assert_eq!(map_pages(8192).count(), 3);
        // the first PMap is at 0x4600 as the spec says
        assert_eq!(section_start(0) + PAGE, 0x4600);
    }

    #[test]
    fn allocations_stay_in_a_section() {
        let f = tempfile::tempfile().unwrap();
        let mut s = Space::new(f);
        assert_eq!(s.alloc(64, 64).unwrap(), 0x4800);
        let mut last = 0;
        for _ in 0..100 {
            last = s.alloc(8192, 64).unwrap();
            assert!(last % 64 == 0);
            let n = (last - FIRST_AMAP) / SECTION;
            assert!(last + 8192 <= section_start(n + 1));
            assert!(last >= section_start(n) + map_pages(n).count() * PAGE);
        }
        assert!(last > section_start(2));
        assert!(s.alloc(0, 64).is_err());
    }

    #[test]
    fn exact_section_end_skips_the_next_amap() {
        let mut s = Space::new(tempfile::tempfile().unwrap());
        let end = section_start(1);
        while end - s.pos > 8192 {
            s.alloc(8192, 64).unwrap();
        }
        let rest = end - s.pos;
        assert_eq!(s.alloc(rest, 64).unwrap() + rest, end);
        assert_eq!(s.pos, end);
        // the next one may not take the AMap of section 1
        assert_eq!(s.alloc(64, 64).unwrap(), end + PAGE);
        assert!(s.bitmaps()[0].iter().all(|b| *b == 0xFF));
        assert_eq!(&s.bitmaps()[1][..2], &[0xFF, 0x80]);
        // a page aligned one leaves a gap that stays free
        let page = s.alloc(PAGE, PAGE).unwrap();
        assert_eq!(page, end + 2 * PAGE);
        assert_eq!(&s.bitmaps()[1][..4], &[0xFF, 0x80, 0xFF, 0]);
    }
}
