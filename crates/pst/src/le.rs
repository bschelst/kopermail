// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Little endian numbers out of byte slices, every read bounds checked. All on-disk
//! numbers of the format are little endian.

use crate::error::{Error, Result};

/// `len` bytes at `at`, or a corrupt error when they are not there.
pub(crate) fn slice<'a>(b: &'a [u8], at: usize, len: usize, what: &'static str) -> Result<&'a [u8]> {
    let end = at.checked_add(len).ok_or(Error::Corrupt(what))?;
    b.get(at..end).ok_or(Error::Corrupt(what))
}

fn array<const N: usize>(b: &[u8], at: usize, what: &'static str) -> Result<[u8; N]> {
    let s = slice(b, at, N, what)?;
    let mut out = [0u8; N];
    out.copy_from_slice(s);
    Ok(out)
}

pub(crate) fn u8_at(b: &[u8], at: usize, what: &'static str) -> Result<u8> {
    b.get(at).copied().ok_or(Error::Corrupt(what))
}

pub(crate) fn u16_at(b: &[u8], at: usize, what: &'static str) -> Result<u16> {
    array::<2>(b, at, what).map(u16::from_le_bytes)
}

pub(crate) fn u32_at(b: &[u8], at: usize, what: &'static str) -> Result<u32> {
    array::<4>(b, at, what).map(u32::from_le_bytes)
}

pub(crate) fn u64_at(b: &[u8], at: usize, what: &'static str) -> Result<u64> {
    array::<8>(b, at, what).map(u64::from_le_bytes)
}

/// A 4 or 8 byte unsigned value (an ANSI or a Unicode BID / IB).
pub(crate) fn uint_at(b: &[u8], at: usize, wide: bool, what: &'static str) -> Result<u64> {
    if wide { u64_at(b, at, what) } else { u32_at(b, at, what).map(u64::from) }
}

/// Writing side: little endian values put into a buffer at a fixed place. The buffers
/// are ours and sized by us, a wrong place is a bug of the writer, so it is checked too.
pub(crate) fn put(buf: &mut [u8], at: usize, bytes: &[u8]) -> Result<()> {
    let end = at.checked_add(bytes.len()).ok_or(Error::Invalid("write out of range"))?;
    buf.get_mut(at..end).ok_or(Error::Invalid("write out of range"))?.copy_from_slice(bytes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_checked() {
        let b = [1u8, 2, 3, 4, 5];
        assert_eq!(u16_at(&b, 0, "x").unwrap(), 0x0201);
        assert_eq!(u32_at(&b, 1, "x").unwrap(), 0x0504_0302);
        assert!(u32_at(&b, 2, "x").is_err());
        assert!(u64_at(&b, 0, "x").is_err());
        assert!(slice(&b, usize::MAX, 2, "x").is_err());
        assert_eq!(uint_at(&b, 0, false, "x").unwrap(), 0x0403_0201);
    }
}
