// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The talk between the app and the PDF worker process over its stdin and stdout:
//! frames of one tag byte, a length (u32, little endian) and the payload. Every read
//! is checked, a broken or too long frame is an error, never a panic or a huge buffer.

use std::io::{self, Read, Write};

use crate::limits::{self, Failure};
use crate::worker::{Bitmap, DocInfo};

/// the worker writes this first, anything before it on stdout is skipped
pub const MAGIC: &[u8; 8] = b"KMPDFW01";
/// junk before MAGIC read at most
pub const MAX_PREAMBLE: usize = 64 * 1024;
/// biggest frame: a PDF at its limit, or a page bitmap (12 MP * 4) with room
const MAX_FRAME: usize = 64 * 1024 * 1024;

const T_OPEN: u8 = b'O';
const T_RENDER: u8 = b'R';
const T_OPENED: u8 = b'o';
const T_PAGE: u8 = b'p';

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Open(Vec<u8>),
    Render { page: u32, scale: f32 },
}

#[derive(Debug, Clone)]
pub enum Reply {
    Opened(Result<DocInfo, Failure>),
    Page(Result<Bitmap, Failure>),
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("pdf worker: {what}"))
}

fn write_frame(w: &mut impl Write, tag: u8, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME {
        return Err(bad("frame too big"));
    }
    w.write_all(&[tag])?;
    w.write_all(&(payload.len() as u32).to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

/// One frame, None at a clean end (nothing more to read).
fn read_frame(r: &mut impl Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut tag = [0u8; 1];
    match r.read_exact(&mut tag) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(bad("frame too big"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(Some((tag[0], buf)))
}

/// Reads the payload of a frame bit by bit.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(bad("frame too short"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> io::Result<u64> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn rest(self) -> &'a [u8] {
        self.0
    }
}

fn put_failure(out: &mut Vec<u8>, f: &Failure) {
    let (code, n) = match f {
        Failure::TooBig(n) => (1, *n as u64),
        Failure::NotPdf => (2, 0),
        Failure::Locked => (3, 0),
        Failure::Damaged => (4, 0),
        Failure::NoPages => (5, 0),
        Failure::TooSlow => (6, 0),
        Failure::Gone => (7, 0),
        Failure::Binary => (8, 0),
        Failure::TextTooBig(n) => (9, *n as u64),
        Failure::NotDocument => (10, 0),
    };
    out.push(code);
    out.extend_from_slice(&n.to_le_bytes());
}

fn get_failure(c: &mut Cursor<'_>) -> io::Result<Failure> {
    let code = c.u8()?;
    let n = usize::try_from(c.u64()?).unwrap_or(usize::MAX);
    Ok(match code {
        1 => Failure::TooBig(n),
        2 => Failure::NotPdf,
        3 => Failure::Locked,
        4 => Failure::Damaged,
        5 => Failure::NoPages,
        6 => Failure::TooSlow,
        7 => Failure::Gone,
        8 => Failure::Binary,
        9 => Failure::TextTooBig(n),
        10 => Failure::NotDocument,
        _ => return Err(bad("unknown failure")),
    })
}

pub fn write_request(w: &mut impl Write, req: &Request) -> io::Result<()> {
    match req {
        Request::Open(bytes) => write_frame(w, T_OPEN, bytes),
        Request::Render { page, scale } => {
            let mut p = page.to_le_bytes().to_vec();
            p.extend_from_slice(&scale.to_bits().to_le_bytes());
            write_frame(w, T_RENDER, &p)
        }
    }
}

pub fn read_request(r: &mut impl Read) -> io::Result<Option<Request>> {
    let Some((tag, buf)) = read_frame(r)? else {
        return Ok(None);
    };
    match tag {
        T_OPEN => Ok(Some(Request::Open(buf))),
        T_RENDER => {
            let mut c = Cursor(&buf);
            let page = c.u32()?;
            let scale = c.f32()?;
            Ok(Some(Request::Render { page, scale }))
        }
        _ => Err(bad("unknown request")),
    }
}

fn encode_info(out: &mut Vec<u8>, info: &DocInfo) {
    out.extend_from_slice(&(info.total.min(u32::MAX as usize) as u32).to_le_bytes());
    let n = info.pages.len().min(limits::MAX_PAGES);
    out.extend_from_slice(&(n as u32).to_le_bytes());
    for (w, h) in info.pages.iter().take(n) {
        out.extend_from_slice(&w.to_bits().to_le_bytes());
        out.extend_from_slice(&h.to_bits().to_le_bytes());
    }
}

fn decode_info(c: &mut Cursor<'_>) -> io::Result<DocInfo> {
    let total = c.u32()? as usize;
    let n = c.u32()? as usize;
    if n > limits::MAX_PAGES {
        return Err(bad("too many pages"));
    }
    let mut pages = Vec::with_capacity(n);
    for _ in 0..n {
        let (w, h) = (c.f32()?, c.f32()?);
        // the worker is ours, still nothing odd reaches the layout
        pages.push(limits::clean_size(w, h));
    }
    Ok(DocInfo { pages, total })
}

fn decode_bitmap(c: Cursor<'_>) -> io::Result<Bitmap> {
    let mut c = c;
    let (width, height) = (c.u32()?, c.u32()?);
    let px = u64::from(width) * u64::from(height);
    if width == 0 || height == 0 || px as f64 > f64::from(limits::MAX_PIXELS) * 1.05 {
        return Err(bad("odd bitmap size"));
    }
    let rgba = c.rest();
    if rgba.len() as u64 != px * 4 {
        return Err(bad("bitmap size does not fit"));
    }
    Ok(Bitmap { width, height, rgba: rgba.to_vec() })
}

pub fn write_reply(w: &mut impl Write, reply: &Reply) -> io::Result<()> {
    let mut out = Vec::new();
    let tag = match reply {
        Reply::Opened(r) => {
            match r {
                Ok(info) => {
                    out.push(0);
                    encode_info(&mut out, info);
                }
                Err(f) => {
                    out.push(1);
                    put_failure(&mut out, f);
                }
            }
            T_OPENED
        }
        Reply::Page(r) => {
            match r {
                Ok(b) => {
                    out.push(0);
                    out.extend_from_slice(&b.width.to_le_bytes());
                    out.extend_from_slice(&b.height.to_le_bytes());
                    out.extend_from_slice(&b.rgba);
                }
                Err(f) => {
                    out.push(1);
                    put_failure(&mut out, f);
                }
            }
            T_PAGE
        }
    };
    write_frame(w, tag, &out)
}

pub fn read_reply(r: &mut impl Read) -> io::Result<Option<Reply>> {
    let Some((tag, buf)) = read_frame(r)? else {
        return Ok(None);
    };
    let mut c = Cursor(&buf);
    let ok = c.u8()? == 0;
    let reply = match (tag, ok) {
        (T_OPENED, true) => Reply::Opened(Ok(decode_info(&mut c)?)),
        (T_OPENED, false) => Reply::Opened(Err(get_failure(&mut c)?)),
        (T_PAGE, true) => Reply::Page(Ok(decode_bitmap(c)?)),
        (T_PAGE, false) => Reply::Page(Err(get_failure(&mut c)?)),
        _ => return Err(bad("unknown reply")),
    };
    Ok(Some(reply))
}

/// Skip what comes before MAGIC (a loader or test runner can print a line first).
pub fn skip_to_magic(r: &mut impl Read) -> io::Result<()> {
    let mut window = [0u8; 8];
    let mut seen = 0usize;
    let mut byte = [0u8; 1];
    while seen < MAX_PREAMBLE + MAGIC.len() {
        r.read_exact(&mut byte)?;
        window.copy_within(1.., 0);
        window[7] = byte[0];
        seen += 1;
        if seen >= MAGIC.len() && &window == MAGIC {
            return Ok(());
        }
    }
    Err(bad("no start mark"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_request(r: Request) -> Request {
        let mut buf = Vec::new();
        write_request(&mut buf, &r).unwrap();
        read_request(&mut buf.as_slice()).unwrap().unwrap()
    }

    fn round_reply(r: Reply) -> Reply {
        let mut buf = Vec::new();
        write_reply(&mut buf, &r).unwrap();
        read_reply(&mut buf.as_slice()).unwrap().unwrap()
    }

    #[test]
    fn requests_go_there_and_back() {
        let open = Request::Open(b"%PDF-1.4 x".to_vec());
        assert_eq!(round_request(open.clone()), open);
        let r = Request::Render { page: 7, scale: 1.5 };
        assert_eq!(round_request(r.clone()), r);
        // nothing at all is a clean end
        assert!(read_request(&mut [].as_slice()).unwrap().is_none());
    }

    #[test]
    fn replies_go_there_and_back() {
        let info = DocInfo { pages: vec![(595., 842.), (842., 595.)], total: 9 };
        let Reply::Opened(Ok(back)) = round_reply(Reply::Opened(Ok(info))) else {
            panic!("info")
        };
        assert_eq!(back.total, 9);
        assert_eq!(back.pages, [(595., 842.), (842., 595.)]);
        for f in [Failure::TooBig(123), Failure::Locked, Failure::TextTooBig(5), Failure::TooSlow] {
            let Reply::Page(Err(g)) = round_reply(Reply::Page(Err(f.clone()))) else {
                panic!("failure")
            };
            assert_eq!(f, g);
        }
        let b = Bitmap { width: 2, height: 1, rgba: vec![1, 2, 3, 255, 4, 5, 6, 255] };
        let Reply::Page(Ok(back)) = round_reply(Reply::Page(Ok(b.clone()))) else {
            panic!("bitmap")
        };
        assert_eq!((back.width, back.height, back.rgba), (2, 1, b.rgba));
    }

    #[test]
    fn broken_frames_are_errors_not_panics() {
        // a length far over the cap
        let mut huge = vec![T_OPEN];
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_request(&mut huge.as_slice()).is_err());
        // cut in the middle
        let mut buf = Vec::new();
        write_request(&mut buf, &Request::Render { page: 1, scale: 1. }).unwrap();
        buf.truncate(buf.len() - 2);
        assert!(read_request(&mut buf.as_slice()).is_err());
        // unknown tag
        let mut odd = vec![b'z'];
        odd.extend_from_slice(&0u32.to_le_bytes());
        assert!(read_request(&mut odd.as_slice()).is_err());
        // a bitmap that says more pixels then it has
        let mut out = vec![0u8];
        out.extend_from_slice(&100u32.to_le_bytes());
        out.extend_from_slice(&100u32.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        let mut frame = Vec::new();
        write_frame(&mut frame, T_PAGE, &out).unwrap();
        assert!(read_reply(&mut frame.as_slice()).is_err());
        // too many pages
        let mut info = vec![0u8];
        info.extend_from_slice(&1u32.to_le_bytes());
        info.extend_from_slice(&u32::MAX.to_le_bytes());
        let mut frame = Vec::new();
        write_frame(&mut frame, T_OPENED, &info).unwrap();
        assert!(read_reply(&mut frame.as_slice()).is_err());
    }

    #[test]
    fn junk_before_the_mark_is_skipped() {
        let mut s = b"running 1 test\n".to_vec();
        s.extend_from_slice(MAGIC);
        s.push(b'x');
        let mut r = s.as_slice();
        skip_to_magic(&mut r).unwrap();
        assert_eq!(r, b"x");
        assert!(skip_to_magic(&mut b"no mark here".as_slice()).is_err());
        let long = vec![b'a'; MAX_PREAMBLE + 100];
        assert!(skip_to_magic(&mut long.as_slice()).is_err());
    }
}
