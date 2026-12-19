// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The opened file: its header, positioned reads and a small cache of b-tree pages.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::header::{HEADER_READ, Header};
use super::{Crypt, Format};
use crate::error::{Error, Result};

/// b-tree pages kept at most (512 bytes each)
const PAGE_CACHE: usize = 8192;

pub(crate) struct Ndb {
    file: Mutex<File>,
    len: u64,
    pub(crate) header: Header,
    pages: Mutex<HashMap<u64, Arc<[u8]>>>,
    /// biggest stream (a value, a table, a node) read in one go
    pub(crate) max_value: u64,
}

impl Ndb {
    pub(crate) fn open(path: &Path, max_value: u64) -> Result<Ndb> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = vec![0u8; HEADER_READ.min(usize::try_from(len).unwrap_or(HEADER_READ))];
        file.read_exact(&mut head)?;
        let header = Header::parse(&head)?;
        Ok(Ndb { file: Mutex::new(file), len, header, pages: Mutex::new(HashMap::new()), max_value })
    }

    pub(crate) fn format(&self) -> Format {
        self.header.format
    }

    pub(crate) fn crypt(&self) -> Crypt {
        self.header.crypt
    }

    /// `len` bytes at `ib`; a range past the end of the file is an error, not a short read.
    pub(crate) fn read_at(&self, ib: u64, len: usize) -> Result<Vec<u8>> {
        let end = ib.checked_add(len as u64).ok_or(Error::Corrupt("offset"))?;
        if end > self.len {
            return Err(Error::Corrupt("offset past the end of the file"));
        }
        let mut buf = vec![0u8; len];
        let mut f = self.file.lock().map_err(|_| Error::Corrupt("file lock"))?;
        f.seek(SeekFrom::Start(ib))?;
        f.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// A 512 byte page, from the cache when it was read before.
    pub(crate) fn page_bytes(&self, ib: u64) -> Result<Arc<[u8]>> {
        if let Some(p) = self.pages.lock().ok().and_then(|c| c.get(&ib).cloned()) {
            return Ok(p);
        }
        let page: Arc<[u8]> = self.read_at(ib, super::PAGE)?.into();
        if let Ok(mut c) = self.pages.lock() {
            if c.len() >= PAGE_CACHE {
                c.clear();
            }
            c.insert(ib, page.clone());
        }
        Ok(page)
    }
}
