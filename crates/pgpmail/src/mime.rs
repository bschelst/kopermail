// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! PGP/MIME (RFC 3156) around a whole mail. The content of a mail (its Content-*
//! headers and body) is lifted out, signed or encrypted, and put back as
//! multipart/signed or multipart/encrypted; From, To, Subject and the rest stay.

use anyhow::{Context, Result, bail};

/// Line endings as mail wants them: every line ends in CRLF (signing is over this).
pub fn crlf(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 40);
    let mut prev = 0u8;
    for &b in raw {
        if b == b'\n' && prev != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        prev = b;
    }
    out
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

/// A mail split in its header fields (each with its folded lines) and its body.
pub struct Parts {
    pub headers: Vec<String>,
    pub body: Vec<u8>,
}

pub fn split(raw: &[u8]) -> Result<Parts> {
    let raw = crlf(raw);
    let end = find(&raw, b"\r\n\r\n", 0).context("the mail has no body")?;
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut headers: Vec<String> = Vec::new();
    for line in head.split("\r\n") {
        if line.starts_with([' ', '\t']) {
            if let Some(last) = headers.last_mut() {
                last.push_str("\r\n");
                last.push_str(line);
            }
        } else if !line.is_empty() {
            headers.push(line.to_owned());
        }
    }
    Ok(Parts {
        headers,
        body: raw[end + 4..].to_vec(),
    })
}

fn name_of(h: &str) -> String {
    h.split(':')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_content(h: &str) -> bool {
    name_of(h).starts_with("content-")
}

/// The value of a header field, unfolded.
pub fn header(parts: &Parts, name: &str) -> Option<String> {
    parts
        .headers
        .iter()
        .find(|h| name_of(h) == name.to_ascii_lowercase())
        .and_then(|h| h.split_once(':'))
        .map(|(_, v)| v.replace("\r\n", "").trim().to_owned())
}

/// A parameter of a header value: boundary="x" or boundary=x.
pub fn param(value: &str, name: &str) -> Option<String> {
    value.split(';').skip(1).find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k.trim().eq_ignore_ascii_case(name)).then(|| v.trim().trim_matches('"').to_owned())
    })
}

/// The content of a mail: its Content-* headers and body, as one mime entity.
pub fn entity(parts: &Parts) -> Vec<u8> {
    let mut out = Vec::new();
    let content: Vec<&String> = parts.headers.iter().filter(|h| is_content(h)).collect();
    if content.is_empty() {
        out.extend_from_slice(b"Content-Type: text/plain; charset=utf-8\r\n");
    }
    for h in content {
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&parts.body);
    out
}

/// The mail again with a new content: the other headers, then this.
pub fn with_content(parts: &Parts, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for h in parts
        .headers
        .iter()
        .filter(|h| !is_content(h) && name_of(h) != "mime-version")
    {
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"MIME-Version: 1.0\r\nContent-Type: ");
    out.extend_from_slice(content_type.as_bytes());
    out.extend_from_slice(b"\r\n\r\n");
    out.extend_from_slice(body);
    out
}

/// The mail with an old content swapped for a whole entity (after decrypting).
pub fn with_entity(parts: &Parts, entity: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for h in parts.headers.iter().filter(|h| !is_content(h)) {
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(&crlf(entity));
    out
}

pub fn boundary() -> String {
    use rand::Rng as _;
    let n: u128 = rand::thread_rng().r#gen();
    format!("=_kopermail_{n:032x}")
}

/// The parts of a multipart body, each exactly as it stands (no line ending of the
/// boundary line in front, no CRLF before the next boundary).
pub fn parts_of(body: &[u8], boundary: &str) -> Result<Vec<Vec<u8>>> {
    if boundary.is_empty() || boundary.len() > 200 {
        bail!("bad boundary");
    }
    let mark = format!("--{boundary}");
    let mut body_crlf = b"\r\n".to_vec();
    body_crlf.extend_from_slice(body);
    let delim = format!("\r\n{mark}");
    let mut starts = Vec::new();
    let mut at = 0;
    while let Some(i) = find(&body_crlf, delim.as_bytes(), at) {
        starts.push(i);
        at = i + delim.len();
        if starts.len() > 100 {
            bail!("too many parts");
        }
    }
    let mut out = Vec::new();
    for w in starts.windows(2) {
        let (s, e) = (w[0], w[1]);
        // after the boundary line itself
        let line_end = find(&body_crlf, b"\r\n", s + delim.len()).context("broken multipart")?;
        // two boundary lines right after each other: the second one starts in the first
        out.push(body_crlf.get(line_end + 2..e).context("broken multipart")?.to_vec());
    }
    if out.is_empty() {
        bail!("no parts found");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_boundaries_are_an_error() {
        assert!(parts_of(b"--b\r\n--b\r\nx\r\n--b--\r\n", "b").is_err());
        assert!(parts_of(b"--b\r\n--bcd\r\n--b--", "b").is_err());
        assert!(parts_of(b"--b--b--b", "b").is_err());
        // a empty part is fine
        assert_eq!(parts_of(b"--b\r\n\r\n--b--\r\n", "b").unwrap(), [b""]);
    }

    #[test]
    fn a_mail_splits_and_goes_back() {
        let mail = b"From: a@x\r\nSubject: Hi\r\n there\r\nMIME-Version: 1.0\r\nContent-Type: text/plain\r\n\r\nbody\r\n";
        let p = split(mail).unwrap();
        assert_eq!(p.headers.len(), 4);
        assert_eq!(header(&p, "subject").as_deref(), Some("Hi there"));
        assert_eq!(entity(&p), b"Content-Type: text/plain\r\n\r\nbody\r\n");
        let back = with_entity(&p, &entity(&p));
        assert!(
            String::from_utf8(back)
                .unwrap()
                .contains("Subject: Hi\r\n there\r\nMIME-Version")
        );
        assert_eq!(
            param("multipart/signed; boundary=\"b1\"; micalg=x", "boundary").as_deref(),
            Some("b1")
        );
    }

    #[test]
    fn multipart_parts_are_exact() {
        let body =
            b"--B\r\nContent-Type: text/plain\r\n\r\none\r\n--B\r\nX: y\r\n\r\ntwo\r\n--B--\r\n";
        let parts = parts_of(body, "B").unwrap();
        assert_eq!(parts[0], b"Content-Type: text/plain\r\n\r\none");
        assert_eq!(parts[1], b"X: y\r\n\r\ntwo");
    }
}
