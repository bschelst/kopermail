// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A connection to one address that was checked already, through the own proxy of
//! the user. For the pictures of the online renderer: socks5, or a CONNECT for a
//! http(s) proxy. The address goes as ip to the proxy, so no second lookup there.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::rustls::pki_types::ServerName;

use crate::{ProxyUrl, Scheme};

/// the biggest answer head we take from a proxy on CONNECT
const MAX_HEAD: usize = 8 * 1024;

/// A stream to talk over, plain tcp or tls to the proxy.
pub trait Tunnel: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Tunnel for T {}

/// A connection to exactly `addr` through the proxy `u`. Never direct, a error when
/// the proxy does not want.
pub async fn tunnel_to(u: &ProxyUrl, addr: SocketAddr) -> io::Result<Box<dyn Tunnel>> {
    let proxy = (u.bare_host(), u.port);
    match u.scheme {
        Scheme::Socks5 => {
            let s = tokio_socks::tcp::Socks5Stream::connect(proxy, addr)
                .await
                .map_err(|e| io::Error::other(format!("socks5 proxy: {e}")))?;
            Ok(Box::new(s.into_inner()))
        }
        Scheme::Http => {
            let tcp = TcpStream::connect(proxy).await?;
            Ok(Box::new(http_connect(tcp, addr).await?))
        }
        Scheme::Https => {
            let tcp = TcpStream::connect(proxy).await?;
            let tls = tls_to_proxy(u.bare_host(), tcp).await?;
            Ok(Box::new(http_connect(tls, addr).await?))
        }
    }
}

/// tls to the proxy itself, its certificate checked against its name
async fn tls_to_proxy(
    host: &str,
    tcp: TcpStream,
) -> io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    use rustls_platform_verifier::ConfigVerifierExt as _;
    let config = ClientConfig::with_platform_verifier().map_err(io::Error::other)?;
    let name = ServerName::try_from(host.to_owned())
        .map_err(|_| io::Error::other("not a valid proxy name"))?;
    TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
}

/// Ask the http proxy for a tunnel to `addr`, the stream back when it said yes.
async fn http_connect<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    addr: SocketAddr,
) -> io::Result<S> {
    s.write_all(format!("CONNECT {addr} HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes())
        .await?;
    s.flush().await?;
    // byte by byte: nothing of the tunnel itself may be eaten here
    let mut head = Vec::with_capacity(256);
    // some proxies end the lines with only \n
    while !head.ends_with(b"\r\n\r\n") && !head.ends_with(b"\n\n") {
        if head.len() >= MAX_HEAD {
            return Err(io::Error::other("the answer of the proxy is too big"));
        }
        head.push(s.read_u8().await?);
    }
    if connect_ok(&head) {
        Ok(s)
    } else {
        Err(io::Error::other("the proxy refused the connection"))
    }
}

/// "HTTP/1.x 2xx ..." on the first line
fn connect_ok(head: &[u8]) -> bool {
    let line = head.split(|b| *b == b'\n').next().unwrap_or_default();
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let mut parts = line.split(|b| *b == b' ');
    match (parts.next(), parts.next()) {
        (Some(v), Some(code)) => {
            v.starts_with(b"HTTP/1.")
                && code.len() == 3
                && code.starts_with(b"2")
                && code.iter().all(u8::is_ascii_digit)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_2xx_answer_is_a_tunnel() {
        assert!(connect_ok(b"HTTP/1.1 200 Connection established\r\n\r\n"));
        assert!(connect_ok(b"HTTP/1.0 200\r\n\r\n"));
        assert!(!connect_ok(b"HTTP/1.1 403 Forbidden\r\n\r\n"));
        assert!(!connect_ok(
            b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"
        ));
        assert!(!connect_ok(b"SSH-2.0-x 200\r\n\r\n"));
        assert!(!connect_ok(b"HTTP/1.1 2000 x\r\n\r\n"));
        assert!(!connect_ok(b""));
    }

    async fn fake_proxy(
        answer: &'static [u8],
    ) -> (tokio::io::DuplexStream, tokio::task::JoinHandle<Vec<u8>>) {
        let (ours, mut theirs) = tokio::io::duplex(4096);
        let task = tokio::spawn(async move {
            let mut got = Vec::new();
            while !got.ends_with(b"\r\n\r\n") {
                match theirs.read_u8().await {
                    Ok(b) => got.push(b),
                    Err(_) => break,
                }
            }
            let _ = theirs.write_all(answer).await;
            got
        });
        (ours, task)
    }

    #[tokio::test]
    async fn connect_asks_for_the_ip_and_keeps_the_rest() {
        let (s, task) = fake_proxy(b"HTTP/1.1 200 OK\r\n\r\nhello").await;
        let addr: SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        let mut s = http_connect(s, addr).await.unwrap();
        let mut rest = [0u8; 5];
        s.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"hello", "the tunnel data must stay in the stream");
        let asked = String::from_utf8(task.await.unwrap()).unwrap();
        assert!(
            asked.starts_with("CONNECT [2001:db8::1]:443 HTTP/1.1\r\n"),
            "{asked}"
        );
    }

    #[tokio::test]
    async fn a_refused_connect_is_a_error() {
        let (s, _task) = fake_proxy(b"HTTP/1.1 403 Forbidden\r\n\r\n").await;
        let addr: SocketAddr = "93.184.216.34:80".parse().unwrap();
        assert!(http_connect(s, addr).await.is_err());
    }

    #[tokio::test]
    async fn bare_newlines_end_the_answer_to() {
        let (s, _task) = fake_proxy(b"HTTP/1.1 200 OK\nVia: x\n\nhello").await;
        let addr: SocketAddr = "93.184.216.34:443".parse().unwrap();
        let mut s = http_connect(s, addr).await.unwrap();
        let mut rest = [0u8; 5];
        s.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"hello", "the tunnel data must stay in the stream");
    }

    #[tokio::test]
    async fn a_endless_answer_is_cut_off() {
        let (ours, mut theirs) = tokio::io::duplex(64 * 1024);
        let _task = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            let _ = theirs.read(&mut buf).await;
            let _ = theirs.write_all(&[b'a'; MAX_HEAD + 16]).await;
        });
        let addr: SocketAddr = "93.184.216.34:443".parse().unwrap();
        assert!(http_connect(ours, addr).await.is_err());
    }
}
