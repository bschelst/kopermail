// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The HEADER and its ROOT ([MS-PST] 2.2.2.5, 2.2.2.6), read for both formats and
//! written for Unicode.

use super::{Bref, Crypt, Format};
use crate::crc::crc32;
use crate::error::{Error, Result};
use crate::le::{put, u8_at, u16_at, u32_at, uint_at};

/// bytes read from the start of the file, enough for both layouts
pub(crate) const HEADER_READ: usize = 564;
const MAGIC: &[u8; 4] = b"!BDN";
const MAGIC_CLIENT: &[u8; 2] = b"SM";
/// wVer we write, and wVerClient ([MS-PST] 2.2.2.6)
const VER_UNICODE: u16 = 23;
const VER_CLIENT: u16 = 19;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Root {
    pub(crate) file_eof: u64,
    pub(crate) amap_last: u64,
    pub(crate) amap_free: u64,
    pub(crate) pmap_free: u64,
    pub(crate) nbt: Bref,
    pub(crate) bbt: Bref,
    pub(crate) amap_valid: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) format: Format,
    pub(crate) crypt: Crypt,
    pub(crate) bid_next_b: u64,
    pub(crate) bid_next_p: u64,
    pub(crate) unique: u32,
    pub(crate) rgnid: [u32; 32],
    pub(crate) root: Root,
}

/// Where the parts sit in each layout.
struct Layout {
    wide: bool,
    bid_next_b: usize,
    bid_next_p: usize,
    unique: usize,
    rgnid: usize,
    root: usize,
    crypt: usize,
}

const UNICODE: Layout = Layout { wide: true, bid_next_b: 516, bid_next_p: 32, unique: 40, rgnid: 44, root: 180, crypt: 513 };
const ANSI: Layout = Layout { wide: false, bid_next_b: 24, bid_next_p: 28, unique: 32, rgnid: 36, root: 164, crypt: 461 };

fn read_root(b: &[u8], at: usize, wide: bool) -> Result<Root> {
    let w = if wide { 8 } else { 4 };
    let f = |i: usize| uint_at(b, at + 4 + i * w, wide, "header root");
    // dwReserved, then four sizes, then two brefs, then fAMapValid
    let brefs = at + 4 + 4 * w;
    let bref = |i: usize| -> Result<Bref> {
        let p = brefs + i * 2 * w;
        Ok(Bref { bid: uint_at(b, p, wide, "header root")?, ib: uint_at(b, p + w, wide, "header root")? })
    };
    Ok(Root {
        file_eof: f(0)?,
        amap_last: f(1)?,
        amap_free: f(2)?,
        pmap_free: f(3)?,
        nbt: bref(0)?,
        bbt: bref(1)?,
        amap_valid: u8_at(b, brefs + 4 * w, "header root")?,
    })
}

impl Header {
    /// The header from the first bytes of the file, with its checksums checked.
    pub(crate) fn parse(b: &[u8]) -> Result<Header> {
        if b.len() < 512 || &b[0..4] != MAGIC || &b[8..10] != MAGIC_CLIENT {
            return Err(Error::NotPst);
        }
        let ver = u16_at(b, 10, "header")?;
        let (format, l) = match ver {
            14 | 15 => (Format::Ansi, &ANSI),
            // only 23 has the layout we know: 36 uses 4k pages and 37 may hold data
            // protected by WIP ([MS-PST] 2.2.2.6), those we refuse in stead of misread
            VER_UNICODE => (Format::Unicode, &UNICODE),
            _ => return Err(Error::Unsupported("file format version")),
        };
        // the whole header must be there: 564 bytes (Unicode) or 512 (ANSI)
        let need = if format == Format::Unicode { HEADER_READ } else { 512 };
        if b.len() < need {
            return Err(Error::Corrupt("header cut short"));
        }
        if crc32(&b[8..8 + 471]) != u32_at(b, 4, "header")? {
            return Err(Error::Crc("header"));
        }
        if format == Format::Unicode {
            let full = b.get(8..524).ok_or(Error::NotPst)?;
            if crc32(full) != u32_at(b, 524, "header")? {
                return Err(Error::Crc("header"));
            }
        }
        let crypt = Crypt::from_byte(u8_at(b, l.crypt, "header")?).ok_or(Error::Unsupported("data encryption"))?;
        let mut rgnid = [0u32; 32];
        for (i, n) in rgnid.iter_mut().enumerate() {
            *n = u32_at(b, l.rgnid + i * 4, "header")?;
        }
        Ok(Header {
            format,
            crypt,
            bid_next_b: uint_at(b, l.bid_next_b, l.wide, "header")?,
            bid_next_p: uint_at(b, l.bid_next_p, l.wide, "header")?,
            unique: u32_at(b, l.unique, "header")?,
            rgnid,
            root: read_root(b, l.root, l.wide)?,
        })
    }

    /// The 564 header bytes of a Unicode file, both checksums filled in.
    pub(crate) fn to_unicode_bytes(&self) -> Result<Vec<u8>> {
        if self.format != Format::Unicode {
            return Err(Error::Unsupported("writing ANSI files"));
        }
        let mut b = vec![0u8; HEADER_READ];
        put(&mut b, 0, MAGIC)?;
        put(&mut b, 8, MAGIC_CLIENT)?;
        put(&mut b, 10, &VER_UNICODE.to_le_bytes())?;
        put(&mut b, 12, &VER_CLIENT.to_le_bytes())?;
        put(&mut b, 14, &[1, 1])?;
        put(&mut b, 32, &self.bid_next_p.to_le_bytes())?;
        put(&mut b, 40, &self.unique.to_le_bytes())?;
        for (i, n) in self.rgnid.iter().enumerate() {
            put(&mut b, 44 + i * 4, &n.to_le_bytes())?;
        }
        let r = &self.root;
        let at = 180;
        for (i, v) in [r.file_eof, r.amap_last, r.amap_free, r.pmap_free].iter().enumerate() {
            put(&mut b, at + 4 + i * 8, &v.to_le_bytes())?;
        }
        for (i, bref) in [r.nbt, r.bbt].iter().enumerate() {
            put(&mut b, at + 36 + i * 16, &bref.bid.to_le_bytes())?;
            put(&mut b, at + 44 + i * 16, &bref.ib.to_le_bytes())?;
        }
        put(&mut b, at + 68, &[r.amap_valid])?;
        // rgbFM and rgbFP are deprecated and MUST be all 0xFF
        b[256..512].fill(0xFF);
        put(&mut b, 512, &[0x80, self.crypt.byte()])?;
        put(&mut b, 516, &self.bid_next_b.to_le_bytes())?;
        let partial = crc32(&b[8..8 + 471]);
        put(&mut b, 4, &partial.to_le_bytes())?;
        let full = crc32(&b[8..524]);
        put(&mut b, 524, &full.to_le_bytes())?;
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Header {
        let mut rgnid = [0x400u32; 32];
        rgnid[2] = 0x404;
        Header {
            format: Format::Unicode,
            crypt: Crypt::Permute,
            bid_next_b: 0x1434,
            bid_next_p: 0x254,
            unique: 0x45,
            rgnid,
            root: Root {
                file_eof: 0x9F_2400,
                amap_last: 0x9B_4400,
                amap_free: 0x12_F240,
                pmap_free: 0,
                nbt: Bref { bid: 0x24B, ib: 0x90_5200 },
                bbt: Bref { bid: 0x253, ib: 0x90_0A00 },
                amap_valid: 2,
            },
        }
    }

    #[test]
    fn unicode_header_goes_round() {
        let h = sample();
        let bytes = h.to_unicode_bytes().unwrap();
        assert_eq!(bytes.len(), HEADER_READ);
        assert_eq!(Header::parse(&bytes).unwrap(), h);
        // the root lands where [MS-PST] 3.2 has it
        assert_eq!(&bytes[0xB8..0xC0], &[0x00, 0x24, 0x9F, 0, 0, 0, 0, 0]);
        assert_eq!(&bytes[0xD8..0xDC], &[0x4B, 0x02, 0, 0]);
    }

    #[test]
    fn damaged_headers_are_refused() {
        let good = sample().to_unicode_bytes().unwrap();
        assert!(matches!(Header::parse(&good[..100]), Err(Error::NotPst)));
        assert!(matches!(Header::parse(&good[..HEADER_READ - 1]), Err(Error::Corrupt(_))));
        let mut bad = good.clone();
        bad[0] = b'X';
        assert!(matches!(Header::parse(&bad), Err(Error::NotPst)));
        let mut bad = good.clone();
        bad[50] ^= 1;
        assert!(matches!(Header::parse(&bad), Err(Error::Crc(_))));
        let mut bad = good;
        bad[520] ^= 1; // in bidNextB, only the full crc covers it
        assert!(matches!(Header::parse(&bad), Err(Error::Crc(_))));
    }

    #[test]
    fn other_unicode_versions_are_unsupported() {
        for ver in [22u16, 24, 36, 37] {
            let mut b = sample().to_unicode_bytes().unwrap();
            b[10..12].copy_from_slice(&ver.to_le_bytes());
            assert!(matches!(Header::parse(&b), Err(Error::Unsupported(_))), "{ver}");
        }
    }

    #[test]
    fn ansi_header_is_read() {
        let mut b = vec![0u8; 512];
        b[0..4].copy_from_slice(MAGIC);
        b[8..10].copy_from_slice(MAGIC_CLIENT);
        b[10] = 14;
        b[24..28].copy_from_slice(&0x40u32.to_le_bytes());
        b[164 + 4..164 + 8].copy_from_slice(&0x5000u32.to_le_bytes());
        b[164 + 20..164 + 24].copy_from_slice(&0x77u32.to_le_bytes());
        b[461] = 1;
        let crc = crc32(&b[8..479]);
        b[4..8].copy_from_slice(&crc.to_le_bytes());
        let h = Header::parse(&b).unwrap();
        assert_eq!(h.format, Format::Ansi);
        assert_eq!(h.crypt, Crypt::Permute);
        assert_eq!(h.bid_next_b, 0x40);
        assert_eq!(h.root.file_eof, 0x5000);
        assert_eq!(h.root.nbt.bid, 0x77);
    }
}
