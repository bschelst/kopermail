// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Damaged files: cut short, bytes flipped, pages zeroed, b-trees pointing at
//! themselves, counts far too big. Reading must end quickly, with an error or with
//! less data, never with a panic or a hang.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use pst::write::{AttachmentContent, NewAttachment, NewMessage, NewRecipient, Writer, WriterOptions};
use pst::{AttachmentData, OpenOptions, Pst, crc32};

fn good_file(path: &Path) -> Vec<u8> {
    let mut w = Writer::create(path, &WriterOptions { display_name: "x".into(), ..Default::default() }).unwrap();
    let inbox = w.folder_path(&["Inbox"], "IPF.Note").unwrap();
    let sub = w.folder_path(&["Inbox", "Sub"], "IPF.Note").unwrap();
    for k in 0..60 {
        let m = NewMessage {
            subject: format!("m{k}"),
            body: "b".repeat(if k == 5 { 9000 } else { 20 }),
            recipients: vec![NewRecipient { name: "r".into(), email: "r@x".into(), ..Default::default() }],
            attachments: if k % 20 == 0 {
                let inner = NewMessage { subject: "in".into(), ..Default::default() };
                vec![
                    NewAttachment { filename: "a".into(), content: AttachmentContent::Bytes(vec![1; 20_000]), ..Default::default() },
                    NewAttachment { filename: "e".into(), content: AttachmentContent::Message(Box::new(inner)), ..Default::default() },
                ]
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        w.add_message(if k % 3 == 0 { sub } else { inbox }, m.clone()).unwrap();
    }
    w.finish().unwrap();
    std::fs::read(path).unwrap()
}

/// Reads all there is; gives how many messages could be read.
fn walk(path: &Path) -> usize {
    let Ok(pst) = Pst::open_with(path, &OpenOptions { max_value: 16 << 20 }) else { return 0 };
    let _ = pst.store_properties();
    let _ = pst.named_properties();
    let Ok(top) = pst.ipm_subtree() else { return 0 };
    let mut seen = HashSet::new();
    let mut todo = vec![(top, 0)];
    let mut read = 0;
    while let Some((folder, depth)) = todo.pop() {
        if depth > 10 || !seen.insert(folder) {
            continue;
        }
        let _ = pst.folder_properties(folder);
        if let Ok(Some(t)) = pst.hierarchy_table(folder) {
            todo.extend(t.rows().iter().map(|r| (r.id, depth + 1)));
        }
        let Ok(Some(t)) = pst.contents_table(folder) else { continue };
        for r in t.rows() {
            for c in 0..t.columns().len() {
                let _ = t.value(r, c);
            }
            if let Ok(m) = pst.message(r.id) {
                read += 1;
                read_message(&m, 0);
            }
        }
    }
    read
}

fn read_message(m: &pst::Message, depth: usize) {
    if let Ok(Some(t)) = m.recipient_table() {
        for r in t.rows() {
            let _ = t.get(r, 0x3003);
        }
    }
    let Ok(Some(t)) = m.attachment_table() else { return };
    for r in t.rows() {
        if let Ok(a) = m.attachment(r.id)
            && let Ok(AttachmentData::Message(inner)) = a.data()
            && depth < 4
        {
            read_message(&inner, depth + 1);
        }
    }
}

fn try_bytes(dir: &Path, bytes: &[u8]) -> usize {
    let p = dir.join("bad.pst");
    std::fs::write(&p, bytes).unwrap();
    let start = Instant::now();
    let n = walk(&p);
    assert!(start.elapsed() < Duration::from_secs(10), "too slow on a damaged file");
    n
}

struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn good_file_reads_all() {
    let dir = tempfile::tempdir().unwrap();
    good_file(&dir.path().join("g.pst"));
    assert_eq!(walk(&dir.path().join("g.pst")), 60);
}

#[test]
fn truncated_files() {
    let dir = tempfile::tempdir().unwrap();
    let good = good_file(&dir.path().join("g.pst"));
    for len in [0, 10, 100, 511, 600, 0x4400, 0x5000, good.len() / 2, good.len() - 512, good.len() - 1] {
        try_bytes(dir.path(), &good[..len]);
    }
}

#[test]
fn random_flips() {
    let dir = tempfile::tempdir().unwrap();
    let good = good_file(&dir.path().join("g.pst"));
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    for _ in 0..300 {
        let mut b = good.clone();
        for _ in 0..1 + rng.next() % 8 {
            let at = (rng.next() % b.len() as u64) as usize;
            b[at] ^= 1 << (rng.next() % 8);
        }
        try_bytes(dir.path(), &b);
    }
}

#[test]
fn zeroed_pages() {
    let dir = tempfile::tempdir().unwrap();
    let good = good_file(&dir.path().join("g.pst"));
    for page in (0x4400..good.len()).step_by(512 * 7) {
        let mut b = good.clone();
        b[page..page + 512].fill(0);
        try_bytes(dir.path(), &b);
    }
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// Fixes the crc of the page at `ib` after a change.
fn reseal(b: &mut [u8], ib: usize) {
    let crc = crc32(&b[ib..ib + 496]);
    b[ib + 500..ib + 504].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn btree_pointing_at_itself() {
    let dir = tempfile::tempdir().unwrap();
    let good = good_file(&dir.path().join("g.pst"));
    // the NBT root of the header (ROOT at 180, BREFNBT at +36)
    let (nbt_bid, nbt_ib) = (u64_at(&good, 216), u64_at(&good, 224) as usize);
    assert!(good[nbt_ib + 491] > 0, "the test wants a nbt with more levels");
    let mut b = good.clone();
    // every child of the root is the root again
    for e in 0..usize::from(b[nbt_ib + 488]) {
        b[nbt_ib + e * 24 + 8..nbt_ib + e * 24 + 16].copy_from_slice(&nbt_bid.to_le_bytes());
        b[nbt_ib + e * 24 + 16..nbt_ib + e * 24 + 24].copy_from_slice(&(nbt_ib as u64).to_le_bytes());
    }
    reseal(&mut b, nbt_ib);
    assert_eq!(try_bytes(dir.path(), &b), 0);
    // and a level that does not go down
    let mut b = good.clone();
    b[nbt_ib + 491] = 8;
    reseal(&mut b, nbt_ib);
    assert_eq!(try_bytes(dir.path(), &b), 0);
}

#[test]
fn huge_counts() {
    let dir = tempfile::tempdir().unwrap();
    let good = good_file(&dir.path().join("g.pst"));
    let (bbt_ib, nbt_ib) = (u64_at(&good, 240) as usize, u64_at(&good, 224) as usize);
    for (ib, field, value) in [(nbt_ib, 488, 0xFF), (bbt_ib, 488, 0xFF), (nbt_ib, 490, 0xFF), (nbt_ib, 490, 0)] {
        let mut b = good.clone();
        b[ib + field] = value;
        reseal(&mut b, ib);
        assert_eq!(try_bytes(dir.path(), &b), 0);
    }
    // a file that says it is far bigger then it is
    let mut b = good.clone();
    b[184..192].copy_from_slice(&u64::MAX.to_le_bytes());
    try_bytes(dir.path(), &b);
}

/// (ib, cb) of every block, from the BBT of a good file.
fn blocks(b: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut todo = vec![u64_at(b, 240) as usize];
    while let Some(ib) = todo.pop() {
        let (count, level) = (usize::from(b[ib + 488]), b[ib + 491]);
        for e in 0..count {
            let at = ib + e * 24;
            if level == 0 {
                out.push((u64_at(b, at + 8) as usize, usize::from(u16::from_le_bytes([b[at + 16], b[at + 17]]))));
            } else {
                todo.push(u64_at(b, at + 16) as usize);
            }
        }
    }
    out
}

#[test]
fn flips_behind_a_good_crc() {
    // the crc keeps most flips out; here the crc is made right again, so the heap,
    // bth, table and subnode code see the damage
    let dir = tempfile::tempdir().unwrap();
    let good = good_file(&dir.path().join("g.pst"));
    let all = blocks(&good);
    assert!(all.len() > 100);
    let mut rng = XorShift(0x1234_5678_9ABC_DEF1);
    for _ in 0..1500 {
        let mut b = good.clone();
        let (ib, cb) = all[(rng.next() % all.len() as u64) as usize];
        if cb == 0 {
            continue;
        }
        for _ in 0..1 + rng.next() % 4 {
            let at = ib + (rng.next() % cb as u64) as usize;
            b[at] = match rng.next() % 3 {
                0 => b[at] ^ (1 << (rng.next() % 8)),
                1 => 0xFF,
                _ => 0,
            };
        }
        let trailer = ib + (cb + 16).div_ceil(64) * 64 - 16;
        let crc = crc32(&b[ib..ib + cb]);
        b[trailer + 4..trailer + 8].copy_from_slice(&crc.to_le_bytes());
        try_bytes(dir.path(), &b);
    }
}
