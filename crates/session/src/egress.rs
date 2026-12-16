// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The only way out of the online renderer. Chromium gets this proxy as its proxy
//! server and connects nowhere else. A name is resolved here once, every address is
//! checked (public only), and the connection goes to exactly that checked address. So a
//! dns answer that changes after the check (dns rebinding) can not point the renderer
//! into the local network: the browser never resolves names itself.

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

const MAX_HEAD: usize = 16 * 1024;
const HEAD_WAIT: Duration = Duration::from_secs(10);
const DNS_WAIT: Duration = Duration::from_secs(3);
const CONNECT_WAIT: Duration = Duration::from_secs(8);
/// a picture of a mail, a minute is plenty
const CONNECTION_LIFE: Duration = Duration::from_secs(60);
const MAX_CONNECTIONS: usize = 32;

/// Name and port to the addresses it resolves to. Real dns in the app, a fake in tests.
pub(crate) type Resolver =
    Arc<dyn Fn(String, u16) -> Pin<Box<dyn Future<Output = Vec<SocketAddr>> + Send>> + Send + Sync>;

pub(crate) fn system_resolver() -> Resolver {
    Arc::new(|host, port| {
        Box::pin(async move {
            match tokio::time::timeout(DNS_WAIT, tokio::net::lookup_host((host.as_str(), port)))
                .await
            {
                Ok(Ok(list)) => list.collect(),
                _ => Vec::new(),
            }
        })
    })
}

/// The same way out for an other client in the app (the new mail drawing fetches the
/// pictures of a mail through it): public addresses only, checked like for the browser.
pub struct PictureProxy(Egress);

impl PictureProxy {
    pub async fn start() -> Result<Self> {
        Ok(Self(start(system_resolver()).await?))
    }

    /// "http://127.0.0.1:port", to give a http client as its proxy for http and https.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.0.port)
    }
}

/// The proxy, it stops when this is dropped.
pub(crate) struct Egress {
    pub port: u16,
    task: JoinHandle<()>,
}

impl Drop for Egress {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Names that are always local, also when some dns would answer for them.
fn local_name(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "localhost"
        || [
            ".localhost",
            ".local",
            ".lan",
            ".internal",
            ".home",
            ".corp",
        ]
        .iter()
        .any(|s| h.ends_with(s))
        || !h.contains('.')
}

/// The one address to connect to: every answer must be public, then the first. A list
/// with one private address in it is refused as a whole (a mixed answer is a trick).
pub(crate) fn pick_target(addrs: &[SocketAddr]) -> Option<SocketAddr> {
    if addrs.is_empty() || !addrs.iter().all(|a| crate::render::public_ip(a.ip())) {
        return None;
    }
    addrs.first().copied()
}

/// Where the request wants to go: (host, port, is CONNECT, the request line for the
/// server when it is plain http).
struct Want {
    host: String,
    port: u16,
    tunnel: bool,
    origin_line: String,
}

fn parse_head(head: &str) -> Result<Want> {
    let line = head.lines().next().context("empty request")?;
    let mut parts = line.split_whitespace();
    let (method, target, version) = (
        parts.next().context("no method")?,
        parts.next().context("no target")?,
        parts.next().unwrap_or("HTTP/1.1"),
    );
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = target.rsplit_once(':').context("no port")?;
        let port: u16 = port.parse().context("bad port")?;
        if port != 443 {
            bail!("only https on 443");
        }
        let host = host.trim_start_matches('[').trim_end_matches(']');
        return Ok(Want {
            host: host.to_owned(),
            port,
            tunnel: true,
            origin_line: String::new(),
        });
    }
    let url = url::Url::parse(target).context("not an absolute url")?;
    if url.scheme() != "http" {
        bail!("only plain http here, https goes through CONNECT");
    }
    let port = url.port_or_known_default().unwrap_or(80);
    if port != 80 {
        bail!("only http on 80");
    }
    let host = url
        .host_str()
        .context("no host")?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    Ok(Want {
        host,
        port,
        tunnel: false,
        origin_line: format!("{method} {path} {version}"),
    })
}

/// The address the request may go to, or why not.
async fn target_for(want: &Want, resolve: &Resolver) -> Result<SocketAddr> {
    if let Ok(ip) = want.host.parse::<IpAddr>() {
        if !crate::render::public_ip(ip) {
            bail!("not a public address");
        }
        return Ok(SocketAddr::new(ip, want.port));
    }
    if local_name(&want.host) {
        bail!("a local name");
    }
    let addrs = resolve(want.host.clone(), want.port).await;
    pick_target(&addrs).context("the name does not point to public addresses only")
}

async fn refuse(mut s: TcpStream) {
    let _ = s
        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await;
}

async fn serve(mut client: TcpStream, resolve: Resolver) -> Result<()> {
    // the head of the request, up to the empty line
    let mut buf = Vec::with_capacity(1024);
    let end = tokio::time::timeout(HEAD_WAIT, async {
        loop {
            let mut chunk = [0u8; 2048];
            let n = client.read(&mut chunk).await?;
            if n == 0 {
                bail!("closed early");
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok(i + 4);
            }
            if buf.len() > MAX_HEAD {
                bail!("request head too big");
            }
        }
    })
    .await
    .context("request head too slow")??;
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let want = match parse_head(&head) {
        Ok(w) => w,
        Err(e) => {
            tracing::debug!("render egress refused: {e:#}");
            refuse(client).await;
            return Ok(());
        }
    };
    let addr = match target_for(&want, &resolve).await {
        Ok(a) => a,
        Err(e) => {
            tracing::debug!("render egress refused: {e:#}");
            refuse(client).await;
            return Ok(());
        }
    };
    // to exactly the checked address, no second lookup. With a own proxy set the
    // picture goes through it too (the ip, so the proxy does no lookup of its own)
    let mut server: Box<dyn netproxy::Tunnel> = match netproxy::manual() {
        Some(u) => tokio::time::timeout(CONNECT_WAIT, netproxy::tunnel_to(&u, addr))
            .await
            .context("connect too slow")??,
        None => Box::new(
            tokio::time::timeout(CONNECT_WAIT, TcpStream::connect(addr))
                .await
                .context("connect too slow")??,
        ),
    };
    if want.tunnel {
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
    } else {
        // plain http: the request again, in origin form, without proxy headers
        let mut out = String::with_capacity(head.len());
        out.push_str(&want.origin_line);
        out.push_str("\r\n");
        for h in head.lines().skip(1) {
            let lower = h.to_ascii_lowercase();
            if h.is_empty() || lower.starts_with("proxy-") || lower.starts_with("connection:") {
                continue;
            }
            out.push_str(h);
            out.push_str("\r\n");
        }
        out.push_str("Connection: close\r\n\r\n");
        server.write_all(out.as_bytes()).await?;
        server.write_all(&buf[end..]).await?;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
    Ok(())
}

/// Start the proxy on a free loopback port.
pub(crate) async fn start(resolve: Resolver) -> Result<Egress> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, peer)) = listener.accept().await else {
                // no free file handles: without a pause this loop takes a whole core
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                continue;
            };
            // only the render browser on this machine
            if !peer.ip().is_loopback() {
                continue;
            }
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                refuse(stream).await;
                continue;
            };
            let resolve = resolve.clone();
            tokio::spawn(async move {
                let _slot = slot;
                if let Err(e) = tokio::time::timeout(CONNECTION_LIFE, serve(stream, resolve)).await
                {
                    tracing::debug!("render egress connection: {e}");
                }
            });
        }
    });
    Ok(Egress { port, task })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a resolver with fixed answers
    fn fake(answer: Vec<SocketAddr>) -> Resolver {
        Arc::new(move |_, _| {
            let a = answer.clone();
            Box::pin(async move { a })
        })
    }

    async fn ask(port: u16, request: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(request.as_bytes()).await.unwrap();
        let mut out = vec![0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut out))
            .await
            .unwrap()
            .unwrap_or(0);
        String::from_utf8_lossy(&out[..n]).to_string()
    }

    #[test]
    fn only_all_public_answers_pass() {
        let public: SocketAddr = "8.8.8.8:443".parse().unwrap();
        let private: SocketAddr = "192.168.1.1:443".parse().unwrap();
        assert_eq!(pick_target(&[public]), Some(public));
        assert_eq!(pick_target(&[public, private]), None);
        assert_eq!(pick_target(&[]), None);
    }

    #[tokio::test]
    async fn local_targets_are_refused_at_the_connection() {
        // the name answers with an internal address: the rebinding case
        let proxy = start(fake(vec!["10.0.0.5:443".parse().unwrap()]))
            .await
            .unwrap();
        for req in [
            "CONNECT rebind.example.com:443 HTTP/1.1\r\nHost: x\r\n\r\n",
            "CONNECT 127.0.0.1:443 HTTP/1.1\r\n\r\n",
            "CONNECT [::1]:443 HTTP/1.1\r\n\r\n",
            "CONNECT localhost:443 HTTP/1.1\r\n\r\n",
            "CONNECT 169.254.169.254:443 HTTP/1.1\r\n\r\n",
            "CONNECT good.example.com:22 HTTP/1.1\r\n\r\n",
            "GET http://192.168.1.1/ HTTP/1.1\r\n\r\n",
            "GET http://printer/ HTTP/1.1\r\n\r\n",
            "GET ftp://x.example.com/ HTTP/1.1\r\n\r\n",
        ] {
            let answer = ask(proxy.port, req).await;
            assert!(answer.starts_with("HTTP/1.1 403"), "{req} gave {answer}");
        }
    }

    #[test]
    fn plain_http_goes_out_in_origin_form() {
        let w = parse_head("GET http://example.com/a/b?x=1 HTTP/1.1\r\nHost: example.com\r\n\r\n")
            .unwrap();
        assert!(!w.tunnel);
        assert_eq!(w.host, "example.com");
        assert_eq!(w.origin_line, "GET /a/b?x=1 HTTP/1.1");
    }
}
