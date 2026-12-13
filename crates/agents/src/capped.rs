// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading the output of a agent with a limit, so a program that spits out one endless
//! line or a endless stream can not eat all memory of the app.

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt};

/// One line of a agent is at most this long (stream json lines with a file in it can
/// be big, so not too small)
pub const MAX_LINE: usize = 16 * 1024 * 1024;
/// All the stdout of one run together, past this the run is stopped
pub const MAX_OUTPUT: u64 = 256 * 1024 * 1024;
/// What we keep of stdout and stderr of a probe, it only needs the first line
pub const MAX_PROBE: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Text(String),
    /// longer as the limit or no utf-8: thrown away, the rest of the run goes on
    Skipped,
}

/// Reads lines with a cap on the length and counts every byte, also of skipped lines.
/// Cancel safe: the half read line is kept here, not in the future, so a `select!`
/// that drops a waiting `next_line` loses nothing (the runner does that all the time).
pub struct CappedLines<R> {
    reader: R,
    max_line: usize,
    /// past this many bytes in total a line ends early as Skipped, also a endless one
    max_total: u64,
    pub total: u64,
    buf: Vec<u8>,
    too_long: bool,
    seen_any: bool,
}

impl<R: AsyncBufRead + Unpin> CappedLines<R> {
    pub fn new(reader: R, max_line: usize, max_total: u64) -> Self {
        Self {
            reader,
            max_line,
            max_total,
            total: 0,
            buf: Vec::new(),
            too_long: false,
            seen_any: false,
        }
    }

    /// The next line without its line end, None at the end of the stream.
    pub async fn next_line(&mut self) -> std::io::Result<Option<Line>> {
        loop {
            // the only await: before it nothing is taken out of the reader yet
            let chunk = self.reader.fill_buf().await?;
            if chunk.is_empty() {
                if !self.seen_any {
                    return Ok(None);
                }
                break;
            }
            self.seen_any = true;
            let (part, done) = match chunk.iter().position(|&b| b == b'\n') {
                Some(i) => (&chunk[..i], Some(i + 1)),
                None => (chunk, None),
            };
            if !self.too_long {
                if self.buf.len() + part.len() > self.max_line {
                    // the line is to long, keep reading to the end of it but drop it
                    self.too_long = true;
                    self.buf = Vec::new();
                } else {
                    self.buf.extend_from_slice(part);
                }
            }
            let used = done.unwrap_or(chunk.len());
            self.total = self.total.saturating_add(used as u64);
            self.reader.consume(used);
            if done.is_some() {
                break;
            }
            if self.total > self.max_total {
                // a endless line without a line end: the caller must see the total
                self.reset();
                return Ok(Some(Line::Skipped));
            }
        }
        let too_long = self.too_long;
        let mut buf = std::mem::take(&mut self.buf);
        self.reset();
        if too_long {
            return Ok(Some(Line::Skipped));
        }
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
        Ok(Some(match String::from_utf8(buf) {
            Ok(text) => Line::Text(text),
            Err(_) => Line::Skipped,
        }))
    }

    fn reset(&mut self) {
        self.buf = Vec::new();
        self.too_long = false;
        self.seen_any = false;
    }
}

/// Reads a stream to the end, keeps only the first `max` bytes. The rest is read and
/// thrown away, so the program on the other side is never blocked on a full pipe.
pub async fn read_capped<R: AsyncRead + Unpin>(mut reader: R, max: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = max.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    async fn all(input: &[u8], max: usize) -> (Vec<Line>, u64) {
        let mut lines = CappedLines::new(BufReader::with_capacity(4, input), max, u64::MAX);
        let mut out = Vec::new();
        while let Some(line) = lines.next_line().await.unwrap() {
            out.push(line);
        }
        (out, lines.total)
    }

    #[tokio::test]
    async fn normal_lines_come_through() {
        let (lines, total) = all(b"one\r\ntwo\nthree", 100).await;
        assert_eq!(
            lines,
            vec![
                Line::Text("one".into()),
                Line::Text("two".into()),
                Line::Text("three".into())
            ]
        );
        assert_eq!(total, 14);
    }

    #[tokio::test]
    async fn a_long_line_is_skipped_and_the_next_one_still_comes() {
        let mut input = vec![b'x'; 50];
        input.extend_from_slice(b"\nok\n");
        let (lines, total) = all(&input, 10).await;
        assert_eq!(lines, vec![Line::Skipped, Line::Text("ok".into())]);
        assert_eq!(total, 54, "the skipped bytes count too");
    }

    #[tokio::test]
    async fn bad_utf8_is_skipped() {
        let (lines, _) = all(b"\xff\xfe\nfine\n", 100).await;
        assert_eq!(lines, vec![Line::Skipped, Line::Text("fine".into())]);
    }

    #[tokio::test]
    async fn a_endless_line_stops_at_the_total() {
        let input = vec![b'x'; 10_000];
        let mut lines = CappedLines::new(BufReader::with_capacity(64, &input[..]), 100, 1000);
        assert_eq!(lines.next_line().await.unwrap(), Some(Line::Skipped));
        assert!(lines.total > 1000 && lines.total < 2000, "{}", lines.total);
    }

    #[tokio::test]
    async fn a_dropped_read_loses_nothing() {
        // the first half of a line comes, the read is dropped (like a select! does),
        // then the rest comes: the whole line must still be there
        let (mut tx, rx) = tokio::io::duplex(64);
        let mut lines = CappedLines::new(BufReader::new(rx), 100, u64::MAX);
        use tokio::io::AsyncWriteExt as _;
        tx.write_all(b"hello ").await.unwrap();
        let first = tokio::time::timeout(std::time::Duration::from_millis(50), lines.next_line()).await;
        assert!(first.is_err(), "no line end yet, the read waits");
        tx.write_all(b"world\n").await.unwrap();
        assert_eq!(lines.next_line().await.unwrap(), Some(Line::Text("hello world".into())));
    }

    #[tokio::test]
    async fn read_capped_keeps_only_the_start() {
        let input = vec![b'a'; 100_000];
        let kept = read_capped(&input[..], 10).await;
        assert_eq!(kept, vec![b'a'; 10]);
    }
}
