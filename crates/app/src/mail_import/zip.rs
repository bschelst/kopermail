// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A small zip reader, only for the mail import: unpacks a .zip (Google Takeout, a zipped
//! Thunderbird profile) into a fresh temp folder of our own. The file is not trusted:
//! names with .. or an absolute path are refused (zip-slip), symlinks and encrypted
//! entries are left out, and the count of entries and folders and the packed and unpacked
//! bytes have a cap against zip bombs. Two entries on the same bytes: the first is left out. Only stored and deflate, with zip64 for the big Takeout files.

use lang::tr;
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use anyhow::{Context as _, Result, bail};

pub(crate) const MAX_ENTRIES: usize = 200_000;
pub(crate) const MAX_TOTAL: u64 = 4 * 1024 * 1024 * 1024;
/// Bytes read of the packed data. A file that does not get smaller is packed a bit bigger
/// then it is, some 0.03% with deflate, so this has room above MAX_TOTAL.
const MAX_PACKED: u64 = MAX_TOTAL + MAX_TOTAL / 64;
/// folders made, a export with a folder per mail still fits
const MAX_DIRS: usize = 50_000;
/// parts in one path, a deep folder tree of a real mailbox has maybe 20
const MAX_DEPTH: usize = 64;
/// a central directory bigger then this is no real one
const MAX_CENTRAL: u64 = 128 * 1024 * 1024;
const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const LOC64_SIG: u32 = 0x0706_4b50;
const CEN_SIG: u32 = 0x0201_4b50;
const LOC_SIG: u32 = 0x0403_4b50;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub entries: usize,
    pub total: u64,
    pub packed: u64,
    pub dirs: usize,
}

pub(crate) const LIMITS: Limits = Limits {
    entries: MAX_ENTRIES,
    total: MAX_TOTAL,
    packed: MAX_PACKED,
    dirs: MAX_DIRS,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub name: Vec<u8>,
    pub method: u16,
    pub flags: u16,
    pub crc: u32,
    pub packed: u64,
    pub size: u64,
    pub offset: u64,
    pub made_by: u16,
    pub attrs: u32,
}

impl Entry {
    /// a unix symlink: made on unix (host 3) and the mode says link
    pub(crate) fn is_symlink(&self) -> bool {
        self.made_by >> 8 == 3 && (self.attrs >> 16) & 0o170000 == 0o120000
    }
}

/// What came out of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub files: usize,
    /// left out: unsafe name, link, encrypted, other method or broken
    pub refused: usize,
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

/// A zip name to a relative path inside the target, None when it is not safe: absolute,
/// a drive letter, a .. part, control chars, a windows device name, too deep. Some("") is a folder
/// entry or only dots.
pub(crate) fn safe_name(raw: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(raw).replace('\\', "/");
    if text.is_empty() || text.starts_with('/') || text.chars().any(char::is_control) {
        return None;
    }
    if text.len() >= 2 && text.as_bytes()[1] == b':' {
        return None;
    }
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for part in text.split('/') {
        match part {
            "" | "." => continue,
            ".." => return None,
            p => {
                let clean: String = p
                    .chars()
                    .map(|c| {
                        if matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                            '_'
                        } else {
                            c
                        }
                    })
                    .collect();
                let clean = clean.trim_end_matches([' ', '.']).to_owned();
                if clean.is_empty() || clean.len() > 255 || device_name(&clean) {
                    return None;
                }
                depth += 1;
                if depth > MAX_DEPTH {
                    return None;
                }
                out.push(clean);
            }
        }
    }
    // only plain parts are in it now, checked once more
    out.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(out)
}

/// A windows device name like CON, nul.txt or Com1.eml, on every system: a zip made
/// for it would write to a device there, and a import is the same everywhere.
fn device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end_matches(' ');
    let up = stem.to_ascii_uppercase();
    if matches!(
        up.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    // COM1..COM9, LPT1..LPT9, also with the superscript digits windows takes
    let Some(rest) = up.strip_prefix("COM").or_else(|| up.strip_prefix("LPT")) else {
        return false;
    };
    let mut c = rest.chars();
    matches!(
        (c.next(), c.next()),
        (Some('1'..='9' | '¹' | '²' | '³'), None)
    )
}

/// (entries, central offset, central size) from the end of the file
fn find_end<R: Read + Seek>(f: &mut R, len: u64) -> Result<(u64, u64, u64)> {
    let tail_len = len.min(22 + 65_535);
    let start = len - tail_len;
    f.seek(SeekFrom::Start(start))?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail)?;
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(&tail, i) == Some(EOCD_SIG))
        .context("this is no zip file")?;
    let count = u16_at(&tail, at + 10).context("broken zip")? as u64;
    let size = u32_at(&tail, at + 12).context("broken zip")? as u64;
    let offset = u32_at(&tail, at + 16).context("broken zip")? as u64;
    if count != 0xFFFF && size != 0xFFFF_FFFF && offset != 0xFFFF_FFFF {
        return Ok((count, offset, size));
    }
    // zip64: the locator sits just before the end record
    let loc = at.checked_sub(20).context("broken zip64")?;
    if u32_at(&tail, loc) != Some(LOC64_SIG) {
        bail!("broken zip64");
    }
    let rec = u64_at(&tail, loc + 8).context("broken zip64")?;
    f.seek(SeekFrom::Start(rec))?;
    let mut r = [0u8; 56];
    f.read_exact(&mut r)?;
    if u32_at(&r, 0) != Some(EOCD64_SIG) {
        bail!("broken zip64");
    }
    let n = u64_at(&r, 32).context("broken zip64")?;
    let size = u64_at(&r, 40).context("broken zip64")?;
    let offset = u64_at(&r, 48).context("broken zip64")?;
    Ok((n, offset, size))
}

/// The entries of a central directory. Stops at the first broken one.
pub(crate) fn parse_central(b: &[u8], count: usize) -> Result<Vec<Entry>> {
    let mut out = Vec::with_capacity(count.min(MAX_ENTRIES));
    let mut i = 0usize;
    for _ in 0..count {
        if u32_at(b, i) != Some(CEN_SIG) {
            bail!("broken zip directory");
        }
        let g = |o: usize| u16_at(b, i + o).context("broken zip directory");
        let made_by = g(4)?;
        let flags = g(8)?;
        let method = g(10)?;
        let crc = u32_at(b, i + 16).context("broken zip directory")?;
        let mut packed = u32_at(b, i + 20).context("broken zip directory")? as u64;
        let mut size = u32_at(b, i + 24).context("broken zip directory")? as u64;
        let (n, m, k) = (g(28)? as usize, g(30)? as usize, g(32)? as usize);
        let attrs = u32_at(b, i + 38).context("broken zip directory")?;
        let mut offset = u32_at(b, i + 42).context("broken zip directory")? as u64;
        let name = b
            .get(i + 46..i + 46 + n)
            .context("broken zip directory")?
            .to_vec();
        let extra = b
            .get(i + 46 + n..i + 46 + n + m)
            .context("broken zip directory")?;
        // zip64 extra (0x0001): only the fields that were full, in this order
        let mut e = 0usize;
        while e + 4 <= extra.len() {
            let (id, len) = (
                u16_at(extra, e).unwrap_or(0),
                u16_at(extra, e + 2).unwrap_or(0) as usize,
            );
            let body = extra.get(e + 4..e + 4 + len).unwrap_or_default();
            if id == 1 {
                let mut p = 0usize;
                for field in [&mut size, &mut packed, &mut offset] {
                    if *field == 0xFFFF_FFFF {
                        *field = u64_at(body, p).context("broken zip64 field")?;
                        p += 8;
                    }
                }
            }
            e += 4 + len;
        }
        out.push(Entry {
            name,
            method,
            flags,
            crc,
            packed,
            size,
            offset,
            made_by,
            attrs,
        });
        i += 46 + n + m + k;
    }
    Ok(out)
}

/// copy `from` into `to` with the crc and the byte budget; Err when over budget
fn copy_checked(
    from: &mut dyn Read,
    to: &mut fs::File,
    budget: &mut u64,
    cancel: &AtomicBool,
) -> Result<(u32, u64)> {
    let mut crc = flate2::Crc::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut n_all = 0u64;
    loop {
        if cancel.load(Relaxed) {
            bail!(crate::mail_import::CANCELLED);
        }
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if n as u64 > *budget {
            bail!(
                "the zip unpacks to more than {} GB, it is refused",
                MAX_TOTAL >> 30
            );
        }
        *budget -= n as u64;
        n_all += n as u64;
        crc.update(&buf[..n]);
        to.write_all(&buf[..n])?;
    }
    Ok((crc.sum(), n_all))
}

/// The packed bytes of one entry. Looks at cancel and the budget at each read: deflate
/// data can go on for gigabytes without giving one byte out.
struct Packed<'a> {
    from: io::Take<&'a mut fs::File>,
    left: &'a mut u64,
    cancel: &'a AtomicBool,
}

impl Read for Packed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Relaxed) {
            return Err(io::Error::other(crate::mail_import::CANCELLED));
        }
        let n = self.from.read(buf)?;
        match self.left.checked_sub(n as u64) {
            Some(left) => *self.left = left,
            None => return Err(io::Error::other(tr!("the zip has too much packed data, it is refused"))),
        }
        Ok(n)
    }
}

/// What is left of the limits while unpacking.
struct Work<'a> {
    total: u64,
    packed: u64,
    max_dirs: usize,
    /// folders made, as seen from the target
    dirs: HashSet<PathBuf>,
    cancel: &'a AtomicBool,
}

impl Work<'_> {
    /// The folder `rel` in `into` with all above it, counted.
    fn make_dirs(&mut self, into: &Path, rel: &Path) -> Result<()> {
        if rel.as_os_str().is_empty() || self.dirs.contains(rel) {
            return Ok(());
        }
        let mut at = PathBuf::new();
        for part in rel.components() {
            at.push(part);
            if self.dirs.contains(&at) {
                continue;
            }
            if self.cancel.load(Relaxed) {
                bail!(crate::mail_import::CANCELLED);
            }
            if self.dirs.len() >= self.max_dirs {
                bail!("the zip has more than {} folders, it is refused", self.max_dirs);
            }
            let full = into.join(&at);
            match fs::create_dir(&full) {
                Ok(()) => {}
                // on windows and macos Inbox and INBOX are the same folder
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && full.is_dir() => {}
                Err(e) => return Err(e.into()),
            }
            self.dirs.insert(at.clone());
        }
        Ok(())
    }
}

/// Where the data of each entry has to stop: at the next entry, the last one at the
/// central directory. In the order of `offsets`.
fn data_ends(offsets: &[u64], central: u64) -> Vec<u64> {
    let mut order: Vec<usize> = (0..offsets.len()).collect();
    order.sort_by_key(|&i| offsets[i]);
    let mut ends = vec![central; offsets.len()];
    for w in order.windows(2) {
        ends[w[0]] = offsets[w[1]];
    }
    ends
}

/// Unpack `zip` into the empty folder `into`.
pub(crate) fn extract(
    zip: &Path,
    into: &Path,
    limits: Limits,
    cancel: &AtomicBool,
) -> Result<Report> {
    let mut f =
        fs::File::open(zip).with_context(|| tr!("{zip} can not be read", zip = zip.display()))?;
    let len = f.metadata()?.len();
    let (count, offset, size) = find_end(&mut f, len)?;
    if count as usize > limits.entries || count > len {
        bail!(
            "the zip has too many entries ({count}), more than {} are refused",
            limits.entries
        );
    }
    if size > MAX_CENTRAL || offset.saturating_add(size) > len {
        bail!("broken zip directory");
    }
    f.seek(SeekFrom::Start(offset))?;
    let mut central = vec![0u8; size as usize];
    f.read_exact(&mut central)?;
    let entries = parse_central(&central, count as usize)?;
    drop(central);
    // the sizes it says: too big is refused before unpacking anything
    let said: u64 = entries
        .iter()
        .map(|e| e.size)
        .fold(0u64, u64::saturating_add);
    if said > limits.total {
        bail!(
            "the zip unpacks to more than {} GB, it is refused",
            limits.total >> 30
        );
    }
    let mut report = Report::default();
    let mut good: Vec<(PathBuf, &Entry)> = Vec::new();
    for e in &entries {
        let Some(rel) = safe_name(&e.name) else {
            report.refused += 1;
            continue;
        };
        let is_dir = e.name.last() == Some(&b'/') || e.name.last() == Some(&b'\\');
        if rel.as_os_str().is_empty() || is_dir {
            continue;
        }
        // encrypted, a link or a method we do not have
        if e.flags & 1 != 0 || e.is_symlink() || !matches!(e.method, 0 | 8) {
            report.refused += 1;
            continue;
        }
        good.push((rel, e));
    }
    let packed = good.iter().map(|(_, e)| e.packed).fold(0u64, u64::saturating_add);
    if packed > limits.packed {
        bail!(tr!("the zip has too much packed data, it is refused"));
    }
    let offsets: Vec<u64> = good.iter().map(|(_, e)| e.offset).collect();
    let ends = data_ends(&offsets, offset);
    let mut work = Work {
        total: limits.total,
        packed: limits.packed,
        max_dirs: limits.dirs,
        dirs: HashSet::new(),
        cancel,
    };
    for ((rel, e), end) in good.iter().zip(ends) {
        match unpack_one(&mut f, e, end, into, rel, &mut work) {
            Ok(()) => report.files += 1,
            Err(err)
                if crate::mail_import::is_cancelled(&err)
                    || err.to_string().contains("refused") =>
            {
                return Err(err);
            }
            Err(err) => {
                tracing::warn!("zip: {} left out: {err:#}", rel.display());
                report.refused += 1;
            }
        }
    }
    Ok(report)
}

fn unpack_one(
    f: &mut fs::File,
    e: &Entry,
    end: u64,
    into: &Path,
    rel: &Path,
    work: &mut Work,
) -> Result<()> {
    f.seek(SeekFrom::Start(e.offset))?;
    let mut head = [0u8; 30];
    f.read_exact(&mut head)?;
    if u32_at(&head, 0) != Some(LOC_SIG) {
        bail!("broken local header");
    }
    let skip = u16_at(&head, 26).unwrap_or(0) as i64 + u16_at(&head, 28).unwrap_or(0) as i64;
    let start = f.seek(SeekFrom::Current(skip))?;
    if start.saturating_add(e.packed) > end {
        bail!("its data runs into the next entry");
    }
    if let Some(dir) = rel.parent() {
        work.make_dirs(into, dir)?;
    }
    let target = &into.join(rel);
    // create_new: a second entry with the same name never writes over the first
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    let packed = Packed {
        from: f.take(e.packed),
        left: &mut work.packed,
        cancel: work.cancel,
    };
    let budget = &mut work.total;
    let cancel = work.cancel;
    let got = if e.method == 8 {
        copy_checked(
            &mut flate2::read::DeflateDecoder::new(packed),
            &mut out,
            budget,
            cancel,
        )
    } else {
        copy_checked(&mut io::BufReader::new(packed), &mut out, budget, cancel)
    };
    let (crc, n) = match got {
        Ok(v) => v,
        Err(err) => {
            drop(out);
            let _ = fs::remove_file(target);
            return Err(err);
        }
    };
    if crc != e.crc || n != e.size {
        drop(out);
        let _ = fs::remove_file(target);
        bail!("crc or size does not match");
    }
    Ok(())
}

#[cfg(test)]
#[path = "zip_tests.rs"]
mod tests;
