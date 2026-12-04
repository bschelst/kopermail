// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The ReactionsSummary property of exchange: a small binary blob with the count per
//! kind and who reacted. The format is not documented, this follows the reader of the
//! MSGReader project (MIT, Outlook/Reaction.cs):
//!
//! - `v` and a version byte (1..=255)
//! - the counts: `<kind>=<u16 le>` pairs until a 0 byte
//! - per reaction: one flag byte (bcc, skin tone), a i32 le time in minutes since
//!   1601, then emoji `,` name `,` address `,`, then bytes in pairs until a 0 byte
//!
//! Anything odd ends the parse, what was read before stays. Never a panic.

use crate::reactions::{ReactionKind, Reactor};

/// a blob bigger than this is not read at all
pub(crate) const MAX_BLOB: usize = 64 * 1024;
/// at most this many people are kept
const MAX_REACTORS: usize = 500;
/// a name, address or emoji longer than this is cut
const MAX_TEXT: usize = 256;
/// RTime "none" of exchange: minutes since 1601 up to the year 4500
const RTIME_MAX: i32 = 1_525_252_320;
/// seconds between 1601-01-01 and 1970-01-01
const EPOCH_1601: i64 = 11_644_473_600;

/// What the blob says: count per kind and the people.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Summary {
    pub counts: Vec<(ReactionKind, u32)>,
    pub who: Vec<Reactor>,
}

struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn byte(&mut self) -> Option<u8> {
        let c = *self.b.get(self.at)?;
        self.at += 1;
        Some(c)
    }

    fn u16_le(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }

    fn i32_le(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes([
            self.byte()?,
            self.byte()?,
            self.byte()?,
            self.byte()?,
        ]))
    }

    /// bytes until `,` (the comma is eaten), as text
    fn until_comma(&mut self) -> Option<String> {
        let start = self.at;
        let len = self.b.get(start..)?.iter().position(|&c| c == b',')?;
        self.at = start + len + 1;
        let raw = &self.b[start..start + len];
        Some(
            String::from_utf8_lossy(raw)
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_TEXT)
                .collect(),
        )
    }

    fn done(&self) -> bool {
        self.at >= self.b.len()
    }
}

/// minutes since 1601 to unix seconds, None for a time out of range
fn rtime(minutes: i32) -> Option<i64> {
    (0..=RTIME_MAX)
        .contains(&minutes)
        .then(|| i64::from(minutes) * 60 - EPOCH_1601)
}

/// The count line: `kind=` and two bytes, until a 0 byte.
fn counts(c: &mut Cursor) -> Option<Vec<(ReactionKind, u32)>> {
    let mut out: Vec<(ReactionKind, u32)> = Vec::new();
    let mut key = Vec::new();
    loop {
        match c.byte()? {
            0 => return Some(out),
            b'=' => {
                let n = u32::from(c.u16_le()?);
                let name = String::from_utf8_lossy(&key);
                let name = name.trim_matches(|ch: char| ch == ',' || ch == ';' || ch.is_whitespace());
                if let Some(k) = ReactionKind::from_emoji(name).or_else(|| ReactionKind::from_name(name)) {
                    match out.iter_mut().find(|(o, _)| *o == k) {
                        Some((_, total)) => *total = total.saturating_add(n),
                        None => out.push((k, n)),
                    }
                }
                key.clear();
            }
            other if key.len() < MAX_TEXT => key.push(other),
            _ => return None,
        }
    }
}

/// One reaction record, None at the end or when it breaks off.
fn record(c: &mut Cursor) -> Option<(Option<ReactionKind>, Reactor)> {
    let _flags = c.byte()?;
    let at = rtime(c.i32_le()?);
    let emoji = c.until_comma()?;
    let name = c.until_comma()?;
    let address = c.until_comma()?;
    // the rest of the record, read like MSGReader does: in pairs till a 0
    let mut ch = c.byte()?;
    while ch != 0 {
        c.byte()?;
        ch = c.byte()?;
    }
    let kind = ReactionKind::from_emoji(&emoji).or_else(|| ReactionKind::from_name(&emoji));
    Some((
        kind,
        Reactor {
            name,
            address,
            kind: kind.unwrap_or(ReactionKind::Like),
            at,
        },
    ))
}

/// Read the blob. None when it is not the format we know (old or other version).
pub(crate) fn parse(b: &[u8]) -> Option<Summary> {
    if b.len() > MAX_BLOB || b.len() < 3 {
        return None;
    }
    if b[0] != b'v' || b[1] == 0 {
        return None;
    }
    let mut c = Cursor { b, at: 2 };
    let counts = counts(&mut c)?;
    let mut who = Vec::new();
    while !c.done() && who.len() < MAX_REACTORS {
        match record(&mut c) {
            // an unknown kind is not shown, it would get the wrong emoji
            Some((Some(_), r)) => who.push(r),
            Some((None, _)) => {}
            None => break,
        }
    }
    Some(Summary { counts, who })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A blob like exchange writes it, for the tests here and in reactions.
    pub(crate) fn blob(counts: &[(&str, u16)], people: &[(&str, &str, &str, i32)]) -> Vec<u8> {
        let mut b = vec![b'v', 1];
        for (k, n) in counts {
            b.extend_from_slice(k.as_bytes());
            b.push(b'=');
            b.extend_from_slice(&n.to_le_bytes());
            b.push(b',');
        }
        b.push(0);
        for (emoji, name, addr, mins) in people {
            b.push(0);
            b.extend_from_slice(&mins.to_le_bytes());
            for part in [emoji, name, addr] {
                b.extend_from_slice(part.as_bytes());
                b.push(b',');
            }
            // some newer field, then the end
            b.extend_from_slice(&[b'x', b'y', 0]);
        }
        b
    }

    #[test]
    fn counts_and_people_come_out() {
        // 2026-12-01 10:00 utc in minutes since 1601
        let mins = ((1_796_119_200 + EPOCH_1601) / 60) as i32;
        let b = blob(
            &[("👍", 2), ("❤", 1)],
            &[
                ("👍", "Ann Peeters", "ann@example.com", mins),
                ("❤", "Bob", "bob@example.com", mins),
            ],
        );
        let s = parse(&b).unwrap();
        assert_eq!(s.counts, vec![(ReactionKind::Like, 2), (ReactionKind::Heart, 1)]);
        assert_eq!(s.who.len(), 2);
        assert_eq!(s.who[0].name, "Ann Peeters");
        assert_eq!(s.who[0].address, "ann@example.com");
        assert_eq!(s.who[0].at, Some(1_796_119_200));
        assert_eq!(s.who[1].kind, ReactionKind::Heart);
    }

    #[test]
    fn garbage_never_panics() {
        assert!(parse(b"").is_none());
        assert!(parse(b"x1\0").is_none());
        assert!(parse(&[b'v', 0, 0]).is_none());
        // the count line never ends
        assert!(parse(&[b'v', 1, b'a', b'=', 1]).is_none());
        // too big
        assert!(parse(&vec![b'v'; MAX_BLOB + 1]).is_none());
        // a record that breaks off keeps what came before
        let mut b = blob(&[("👍", 1)], &[("👍", "Ann", "a@x", 5)]);
        b.extend_from_slice(&[0, 1, 2, 3]);
        let s = parse(&b).unwrap();
        assert_eq!(s.who.len(), 1);
        // every byte value at every place: no panic
        for len in 0..40 {
            for fill in [0u8, b',', b'=', 0xff, b'v'] {
                let mut x = vec![b'v', 1];
                x.extend(std::iter::repeat_n(fill, len));
                let _ = parse(&x);
            }
        }
    }

    #[test]
    fn odd_times_and_kinds() {
        assert_eq!(rtime(-1), None);
        assert_eq!(rtime(RTIME_MAX + 1), None);
        assert_eq!(rtime(0), Some(-EPOCH_1601));
        // an unknown emoji is skipped, the names by word work too
        let b = blob(&[("like", 1), ("🦀", 3)], &[("🦀", "C", "c@x", 1), ("like", "D", "d@x", 1)]);
        let s = parse(&b).unwrap();
        assert_eq!(s.counts, vec![(ReactionKind::Like, 1)]);
        assert_eq!(s.who.len(), 1);
        assert_eq!(s.who[0].name, "D");
    }

    #[test]
    fn long_names_are_cut_and_control_chars_gone() {
        let long = "n".repeat(1000);
        let b = blob(&[], &[("👍", &format!("A\u{7}{long}"), "a@x", 1)]);
        let s = parse(&b).unwrap();
        assert_eq!(s.who[0].name.chars().count(), MAX_TEXT);
        assert!(s.who[0].name.starts_with("An"));
    }
}
