// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The devtools of an android WebView: a websocket on a abstract unix socket
//! (`webview_devtools_remote_<pid>`), made to look like the NUL pipe of a desktop
//! browser. So the relay and the guard stay the same for both.
//!
//! Only the app itself (same uid) and adb may open that socket, chromium checks it.
//! Server frames come unmasked, ours go masked as the websocket rfc wants.

use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{self, Read, Write};

/// the same cap as the relay: a mail with big attachments is one message
pub const MAX_MESSAGE: usize = 96 * 1024 * 1024;
/// a http answer on the upgrade is a few hundred bytes
const MAX_HEADERS: usize = 16 * 1024;
/// ping, pong and close carry at most this much
const MAX_CONTROL: usize = 125;

const OP_CONTINUATION: u8 = 0x0;
const OP_TEXT: u8 = 0x1;
const OP_BINARY: u8 = 0x2;
const OP_CLOSE: u8 = 0x8;

pub type PipeEnds = (Box<dyn Read + Send>, Box<dyn Write + Send>);

/// A open devtools connection to a WebView. The WebView lives on after kopermail is
/// gone, so its socket must be shut by hand, else the reading thread waits forever.
pub struct Devtools {
    pub pipes: PipeEnds,
    pub closer: Box<dyn FnOnce() + Send>,
}

/// The socket name of the WebView devtools in the process `pid`.
pub fn socket_name(pid: u32) -> String {
    format!("webview_devtools_remote_{pid}")
}

/// Open the browser endpoint of the WebView devtools in process `pid`.
#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn connect_webview(pid: u32) -> io::Result<Devtools> {
    #[cfg(target_os = "android")]
    use std::os::android::net::SocketAddrExt as _;
    #[cfg(target_os = "linux")]
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::net::{SocketAddr, UnixStream};

    let addr = SocketAddr::from_abstract_name(socket_name(pid))?;
    let mut stream = UnixStream::connect_addr(&addr)?;
    // a WebView that takes the socket but never answers may not hang this thread for
    // ever: a limit for the upgrade only, the session itself waits as long as it wants
    stream.set_read_timeout(Some(HANDSHAKE_LIMIT))?;
    stream.set_write_timeout(Some(HANDSHAKE_LIMIT))?;
    handshake(&mut stream)?;
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    let reader = stream.try_clone()?;
    let closer = stream.try_clone()?;
    Ok(Devtools {
        pipes: (
            Box::new(WsReader::new(reader)),
            Box::new(WsWriter::new(stream)),
        ),
        closer: Box::new(move || {
            let _ = closer.shutdown(std::net::Shutdown::Both);
        }),
    })
}

/// how long the http upgrade of the devtools socket may take
#[cfg(any(target_os = "android", target_os = "linux"))]
const HANDSHAKE_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The http upgrade to the browser endpoint.
pub fn handshake<S: Read + Write>(stream: &mut S) -> io::Result<()> {
    // the key only has to be there, the socket is local and checked on uid
    let request = "GET /devtools/browser HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n\
                   Connection: Upgrade\r\nSec-WebSocket-Key: a29wZXJtYWlsLWdhdGV3YXk=\r\n\
                   Sec-WebSocket-Version: 13\r\n\r\n";
    stream.write_all(request.as_bytes())?;
    stream.flush()?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= MAX_HEADERS {
            return Err(bad("devtools upgrade answer too long"));
        }
        stream.read_exact(&mut byte)?;
        head.push(byte[0]);
    }
    if head.starts_with(b"HTTP/1.1 101") {
        Ok(())
    } else {
        let line = String::from_utf8_lossy(&head);
        let first = line.lines().next().unwrap_or_default();
        Err(bad(&format!("devtools upgrade refused: {first}")))
    }
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// Reads websocket messages, gives them out as `message\0`, like the pipe does.
pub struct WsReader<R> {
    inner: R,
    out: Vec<u8>,
    pos: usize,
    closed: bool,
}

impl<R: Read> WsReader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            out: Vec::new(),
            pos: 0,
            closed: false,
        }
    }

    /// The next whole message plus its NUL in `out`, false when the other side closed.
    fn next_message(&mut self) -> io::Result<bool> {
        self.out.clear();
        self.pos = 0;
        loop {
            let mut head = [0u8; 2];
            match self.inner.read_exact(&mut head) {
                Ok(()) => {}
                // closed between two frames is a normal end
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && self.out.is_empty() => {
                    return Ok(false);
                }
                Err(e) => return Err(e),
            }
            let fin = head[0] & 0x80 != 0;
            let op = head[0] & 0x0f;
            let len = self.frame_len(head[1] & 0x7f)?;
            let mask = if head[1] & 0x80 != 0 {
                let mut m = [0u8; 4];
                self.inner.read_exact(&mut m)?;
                Some(m)
            } else {
                None
            };
            if op == OP_CLOSE {
                return Ok(false);
            }
            let data = matches!(op, OP_TEXT | OP_BINARY | OP_CONTINUATION);
            if data && self.out.len() + len > MAX_MESSAGE {
                return Err(bad("devtools message over the limit"));
            }
            // a control frame (ping, pong) is never more then 125 bytes (rfc 6455 5.5)
            if !data && len > MAX_CONTROL {
                return Err(bad("devtools control frame too big"));
            }
            // ping and pong are read and dropped, chromium does not ping its devtools
            let mut payload = vec![0u8; len];
            self.inner.read_exact(&mut payload)?;
            if let Some(m) = mask {
                payload
                    .iter_mut()
                    .enumerate()
                    .for_each(|(i, b)| *b ^= m[i & 3]);
            }
            if data {
                self.out.extend_from_slice(&payload);
                if fin {
                    self.out.push(0);
                    return Ok(true);
                }
            }
        }
    }

    fn frame_len(&mut self, short: u8) -> io::Result<usize> {
        let len = match short {
            126 => {
                let mut b = [0u8; 2];
                self.inner.read_exact(&mut b)?;
                u64::from(u16::from_be_bytes(b))
            }
            127 => {
                let mut b = [0u8; 8];
                self.inner.read_exact(&mut b)?;
                u64::from_be_bytes(b)
            }
            n => u64::from(n),
        };
        usize::try_from(len)
            .ok()
            .filter(|&l| l <= MAX_MESSAGE)
            .ok_or_else(|| bad("devtools frame over the limit"))
    }
}

impl<R: Read> Read for WsReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.out.len() && (self.closed || !self.next_message()?) {
            self.closed = true;
            return Ok(0);
        }
        let n = buf.len().min(self.out.len() - self.pos);
        buf[..n].copy_from_slice(&self.out[self.pos..self.pos + n]);
        self.pos += n;
        // a big message must not keep its memory after it went out
        if self.pos == self.out.len() && self.out.capacity() > 1 << 20 {
            self.out = Vec::new();
            self.pos = 0;
        }
        Ok(n)
    }
}

/// Takes `message\0` like the pipe, sends each message as one masked text frame.
pub struct WsWriter<W> {
    inner: W,
    msg: Vec<u8>,
}

impl<W: Write> WsWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            msg: Vec::new(),
        }
    }

    fn send(&mut self) -> io::Result<()> {
        let frame = encode_frame(&self.msg, mask_key());
        self.msg.clear();
        if self.msg.capacity() > 1 << 20 {
            self.msg = Vec::new();
        }
        self.inner.write_all(&frame)
    }
}

impl<W: Write> Write for WsWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut rest = buf;
        while let Some(p) = rest.iter().position(|&b| b == 0) {
            self.msg.extend_from_slice(&rest[..p]);
            self.send()?;
            rest = &rest[p + 1..];
        }
        if self.msg.len() + rest.len() > MAX_MESSAGE {
            return Err(bad("devtools message over the limit"));
        }
        self.msg.extend_from_slice(rest);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The rfc wants a mask from the client, it is no secret on a local socket: the
/// random seed of std's hasher is enough, no extra crate for it
fn mask_key() -> [u8; 4] {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u8(0);
    let v = h.finish();
    [v as u8, (v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8]
}

fn encode_frame(payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut f = Vec::with_capacity(payload.len() + 14);
    f.push(0x80 | OP_TEXT);
    match payload.len() {
        n if n < 126 => f.push(0x80 | n as u8),
        n if n <= 0xffff => {
            f.push(0x80 | 126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            f.push(0x80 | 127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// a frame like chromium sends it: not masked
    fn server_frame(op: u8, fin: bool, payload: &[u8]) -> Vec<u8> {
        let mut f = vec![if fin { 0x80 | op } else { op }];
        match payload.len() {
            n if n < 126 => f.push(n as u8),
            n if n <= 0xffff => {
                f.push(126);
                f.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                f.push(127);
                f.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        f.extend_from_slice(payload);
        f
    }

    /// decode our own masked frames back to the messages
    fn decode_client(mut data: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while !data.is_empty() {
            assert_eq!(data[0], 0x81);
            assert!(data[1] & 0x80 != 0, "client frames must be masked");
            let (len, mut at) = match data[1] & 0x7f {
                126 => (u16::from_be_bytes([data[2], data[3]]) as usize, 4),
                127 => (
                    u64::from_be_bytes(data[2..10].try_into().unwrap()) as usize,
                    10,
                ),
                n => (n as usize, 2),
            };
            let mask = [data[at], data[at + 1], data[at + 2], data[at + 3]];
            at += 4;
            out.push(
                data[at..at + len]
                    .iter()
                    .enumerate()
                    .map(|(i, b)| b ^ mask[i & 3])
                    .collect(),
            );
            data = &data[at + len..];
        }
        out
    }

    #[test]
    fn messages_come_out_like_the_pipe() {
        let big = vec![b'x'; 70_000];
        let mut wire = server_frame(OP_TEXT, true, b"{\"id\":1}");
        // a message in two parts, with a ping in between
        wire.extend(server_frame(OP_TEXT, false, b"{\"id\":"));
        wire.extend(server_frame(0x9, true, b"p"));
        wire.extend(server_frame(OP_CONTINUATION, true, b"2}"));
        wire.extend(server_frame(OP_TEXT, true, &big));
        wire.extend(server_frame(OP_CLOSE, true, b""));
        let mut all = Vec::new();
        WsReader::new(Cursor::new(wire))
            .read_to_end(&mut all)
            .unwrap();
        let mut want = b"{\"id\":1}\0{\"id\":2}\0".to_vec();
        want.extend_from_slice(&big);
        want.push(0);
        assert_eq!(all, want);
    }

    #[test]
    fn a_closed_socket_between_frames_is_the_end() {
        let wire = server_frame(OP_TEXT, true, b"a");
        let mut all = Vec::new();
        WsReader::new(Cursor::new(wire))
            .read_to_end(&mut all)
            .unwrap();
        assert_eq!(all, b"a\0");
    }

    #[test]
    fn a_cut_frame_is_an_error() {
        let mut wire = server_frame(OP_TEXT, true, b"abcdef");
        wire.truncate(4);
        let mut all = Vec::new();
        assert!(
            WsReader::new(Cursor::new(wire))
                .read_to_end(&mut all)
                .is_err()
        );
    }

    #[test]
    fn a_frame_over_the_limit_is_refused() {
        let mut wire = vec![0x81, 127];
        wire.extend_from_slice(&(MAX_MESSAGE as u64 + 1).to_be_bytes());
        let mut buf = [0u8; 8];
        assert!(WsReader::new(Cursor::new(wire)).read(&mut buf).is_err());
    }

    #[test]
    fn a_big_ping_is_refused_before_it_is_read() {
        // a ping (0x89) that says almost 64 KiB: no buffer for it, a error at once
        let mut wire = vec![0x89, 126];
        wire.extend_from_slice(&u16::MAX.to_be_bytes());
        let mut buf = [0u8; 8];
        let err = WsReader::new(Cursor::new(wire)).read(&mut buf).unwrap_err();
        assert!(err.to_string().contains("control frame"), "{err}");
    }

    #[test]
    fn pipe_messages_go_out_as_masked_frames() {
        let big = vec![b'y'; 300];
        let mut w = WsWriter::new(Vec::new());
        // split over writes, the way the pipe writer may get it
        w.write_all(b"{\"id\":1}\0{\"id").unwrap();
        w.write_all(b"\":2}\0").unwrap();
        w.write_all(&big).unwrap();
        w.write_all(b"\0").unwrap();
        let msgs = decode_client(&w.inner);
        assert_eq!(
            msgs,
            vec![b"{\"id\":1}".to_vec(), b"{\"id\":2}".to_vec(), big]
        );
    }

    struct Duplex {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }
    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }
    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_upgrade_is_checked() {
        let ok = b"HTTP/1.1 101 WebSocket Protocol Handshake\r\nUpgrade: WebSocket\r\n\r\n";
        let mut d = Duplex {
            input: Cursor::new(ok.to_vec()),
            output: Vec::new(),
        };
        handshake(&mut d).unwrap();
        assert!(d.output.starts_with(b"GET /devtools/browser HTTP/1.1\r\n"));

        let no = b"HTTP/1.1 404 Not Found\r\n\r\n";
        let mut d = Duplex {
            input: Cursor::new(no.to_vec()),
            output: Vec::new(),
        };
        assert!(handshake(&mut d).unwrap_err().to_string().contains("404"));

        let endless = vec![b'a'; MAX_HEADERS + 10];
        let mut d = Duplex {
            input: Cursor::new(endless),
            output: Vec::new(),
        };
        assert!(handshake(&mut d).is_err());
    }
}
