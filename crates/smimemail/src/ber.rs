// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! BER to DER. The der crate only reads DER, but mail programs write S/MIME in BER
//! a lot: open lengths (ended by two zero bytes) and the content cut in OCTET STRING
//! pieces. Here every length gets written out and the pieces are put together again.
//! The encrypted content of an EncryptedContentInfo is `[0] IMPLICIT OCTET STRING`, in
//! BER also in pieces, that one goes back to a primitive [0].
//!
//! Its hostile input: depth, size and count are capped, anything that does not parse
//! whole is an error.

use anyhow::{Result, bail};

const MAX_DEPTH: usize = 64;
const MAX_NODES: usize = 200_000;

const OCTET_STRING: u8 = 0x04;
const OID: u8 = 0x06;
const SEQUENCE: u8 = 0x30;
const CTX0_CONSTRUCTED: u8 = 0xA0;
const CTX0_PRIMITIVE: u8 = 0x80;
/// 1.2.840.113549.1.7.1 (pkcs7 data), the bytes inside the OID
const DATA_OID: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01];

#[derive(Debug)]
struct Node {
    tag: Vec<u8>,
    body: Body,
}

#[derive(Debug)]
enum Body {
    Bytes(Vec<u8>),
    Kids(Vec<Node>),
}

/// One BER element (with nothing behind it, zero padding excepted) as DER.
pub fn to_der(input: &[u8]) -> Result<Vec<u8>> {
    let mut count = 0usize;
    let (node, used) = read(input, 0, &mut count)?;
    if input[used..].iter().any(|b| *b != 0) {
        bail!("garbage after the cms data");
    }
    let mut out = Vec::with_capacity(input.len());
    write(&tidy(node), &mut out);
    Ok(out)
}

fn read(buf: &[u8], depth: usize, count: &mut usize) -> Result<(Node, usize)> {
    if depth > MAX_DEPTH {
        bail!("cms nested too deep");
    }
    *count += 1;
    if *count > MAX_NODES {
        bail!("cms has too many elements");
    }
    let first = *buf.first().ok_or_else(|| anyhow::anyhow!("cms cut short"))?;
    let mut at = 1usize;
    if first & 0x1F == 0x1F {
        // tag number in more bytes, the last one has the high bit off
        loop {
            let b = *buf.get(at).ok_or_else(|| anyhow::anyhow!("cms tag cut short"))?;
            at += 1;
            if at > 6 {
                bail!("cms tag too long");
            }
            if b & 0x80 == 0 {
                break;
            }
        }
    }
    let tag = buf[..at].to_vec();
    let constructed = first & 0x20 != 0;
    let lb = *buf.get(at).ok_or_else(|| anyhow::anyhow!("cms length cut short"))?;
    at += 1;
    let len = if lb == 0x80 {
        None
    } else if lb < 0x80 {
        Some(usize::from(lb))
    } else {
        let n = usize::from(lb & 0x7F);
        if n > 4 {
            bail!("cms length too big");
        }
        let bytes = buf.get(at..at + n).ok_or_else(|| anyhow::anyhow!("cms length cut short"))?;
        at += n;
        Some(bytes.iter().fold(0usize, |a, b| (a << 8) | usize::from(*b)))
    };
    match (constructed, len) {
        (false, None) => bail!("open length on a primitive"),
        (false, Some(l)) => {
            let end = at.checked_add(l).filter(|e| *e <= buf.len());
            let end = end.ok_or_else(|| anyhow::anyhow!("cms content cut short"))?;
            Ok((Node { tag, body: Body::Bytes(buf[at..end].to_vec()) }, end))
        }
        (true, Some(l)) => {
            let end = at.checked_add(l).filter(|e| *e <= buf.len());
            let end = end.ok_or_else(|| anyhow::anyhow!("cms content cut short"))?;
            let mut kids = Vec::new();
            let mut pos = at;
            while pos < end {
                let (k, used) = read(&buf[pos..end], depth + 1, count)?;
                kids.push(k);
                pos += used;
            }
            Ok((Node { tag, body: Body::Kids(kids) }, end))
        }
        (true, None) => {
            let mut kids = Vec::new();
            let mut pos = at;
            loop {
                match buf.get(pos..pos + 2) {
                    Some([0, 0]) => break,
                    Some(_) => {}
                    None => bail!("open cms length never ended"),
                }
                let (k, used) = read(&buf[pos..], depth + 1, count)?;
                kids.push(k);
                pos += used;
            }
            Ok((Node { tag, body: Body::Kids(kids) }, pos + 2))
        }
    }
}

/// The bytes of OCTET STRING pieces (pieces in pieces too), None if something else is in.
fn joined(kids: &[Node]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for k in kids {
        let base = *k.tag.first()? & !0x20;
        if base != OCTET_STRING {
            return None;
        }
        match &k.body {
            Body::Bytes(b) => out.extend_from_slice(b),
            Body::Kids(inner) => out.extend(joined(inner)?),
        }
    }
    Some(out)
}

fn tidy(node: Node) -> Node {
    let Node { tag, body } = node;
    let kids = match body {
        Body::Bytes(b) => return Node { tag, body: Body::Bytes(b) },
        Body::Kids(k) => k,
    };
    // a constructed OCTET STRING: one primitive
    if tag == [OCTET_STRING | 0x20]
        && let Some(b) = joined(&kids)
    {
        return Node { tag: vec![OCTET_STRING], body: Body::Bytes(b) };
    }
    let mut kids: Vec<Node> = kids.into_iter().map(tidy).collect();
    // EncryptedContentInfo: SEQUENCE { data oid, algorithm SEQUENCE, [0] pieces }
    if tag == [SEQUENCE] && kids.len() == 3 {
        let is_data = matches!(&kids[0], Node { tag, body: Body::Bytes(b) } if tag == &[OID] && b == DATA_OID);
        let alg = kids[1].tag == [SEQUENCE];
        if is_data && alg && kids[2].tag == [CTX0_CONSTRUCTED] {
            let piece = match &kids[2].body {
                Body::Kids(k) => joined(k),
                Body::Bytes(_) => None,
            };
            if let Some(b) = piece {
                kids[2] = Node { tag: vec![CTX0_PRIMITIVE], body: Body::Bytes(b) };
            }
        }
    }
    Node { tag, body: Body::Kids(kids) }
}

fn content_len(n: &Node) -> usize {
    match &n.body {
        Body::Bytes(b) => b.len(),
        Body::Kids(k) => k.iter().map(total_len).sum(),
    }
}

fn len_bytes(l: usize) -> Vec<u8> {
    if l < 0x80 {
        return vec![l as u8];
    }
    let be = l.to_be_bytes();
    let skip = be.iter().take_while(|b| **b == 0).count();
    let mut out = vec![0x80 | (be.len() - skip) as u8];
    out.extend_from_slice(&be[skip..]);
    out
}

fn total_len(n: &Node) -> usize {
    let c = content_len(n);
    n.tag.len() + len_bytes(c).len() + c
}

fn write(n: &Node, out: &mut Vec<u8>) {
    out.extend_from_slice(&n.tag);
    out.extend(len_bytes(content_len(n)));
    match &n.body {
        Body::Bytes(b) => out.extend_from_slice(b),
        Body::Kids(k) => k.iter().for_each(|c| write(c, out)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_lengths_and_pieces_become_der() {
        // SEQUENCE (open) { OCTET STRING constructed (open) { "ab", "c" } }
        let ber = [0x30, 0x80, 0x24, 0x80, 0x04, 0x02, b'a', b'b', 0x04, 0x01, b'c', 0, 0, 0, 0];
        assert_eq!(to_der(&ber).unwrap(), [0x30, 0x05, 0x04, 0x03, b'a', b'b', b'c']);
    }

    #[test]
    fn encrypted_content_pieces_go_back_to_implicit_primitive() {
        let mut ber = vec![0x30, 0x80, 0x06, 0x09];
        ber.extend_from_slice(DATA_OID);
        ber.extend_from_slice(&[0x30, 0x00, 0xA0, 0x80, 0x04, 0x01, 1, 0x04, 0x01, 2, 0, 0, 0, 0]);
        let der = to_der(&ber).unwrap();
        assert!(der.ends_with(&[0x30, 0x00, 0x80, 0x02, 1, 2]));
    }

    #[test]
    fn broken_input_is_an_error() {
        assert!(to_der(&[0x30, 0x80, 0x04, 0x01]).is_err());
        assert!(to_der(&[0x04, 0x05, 1]).is_err());
        assert!(to_der(&[]).is_err());
        let deep: Vec<u8> = std::iter::repeat_n([0x30u8, 0x80], 100).flatten().collect();
        assert!(to_der(&deep).is_err());
    }
}
