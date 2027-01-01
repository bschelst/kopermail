// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The proxy the user picked in the settings: the system one (default, the
//! HTTP(S)_PROXY / ALL_PROXY variables), none at all, or a own one. Every http client
//! of the app is made through `apply`, so they all go the same way. The imap, pop3
//! and smtp connections only go over a socks5 proxy, a http proxy is for http only.
//! The pictures of the online renderer go through `tunnel_to` with every kind.
//!
//! The choice is kept for the whole process: the app sets it at the start and after
//! every change of the settings.

use std::sync::RwLock;

mod tunnel;
pub use tunnel::{Tunnel, tunnel_to};

/// the longest proxy address we take
pub const MAX_URL: usize = 300;

/// Kind of a own proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
    Socks5,
}

impl Scheme {
    fn prefix(self) -> &'static str {
        match self {
            Self::Http => "http://",
            Self::Https => "https://",
            Self::Socks5 => "socks5://",
        }
    }
}

/// A checked proxy address: scheme, host and port, nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyUrl {
    pub scheme: Scheme,
    /// a name, a ipv4 address or a ipv6 one in [brackets]
    pub host: String,
    pub port: u16,
}

impl ProxyUrl {
    /// The address as the user sees it, also how it is saved.
    pub fn text(&self) -> String {
        format!("{}{}:{}", self.scheme.prefix(), self.host, self.port)
    }

    /// For reqwest: socks5h so the name of the server is looked up by the proxy,
    /// like the imap connections do. Else a network that only resolves at the proxy
    /// would fail.
    fn for_reqwest(&self) -> String {
        match self.scheme {
            Scheme::Socks5 => format!("socks5h://{}:{}", self.host, self.port),
            _ => self.text(),
        }
    }

    /// host without the brackets of ipv6, for a socket connect
    fn bare_host(&self) -> &str {
        self.host.trim_start_matches('[').trim_end_matches(']')
    }
}

/// What the user picked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Proxy {
    /// like before: the proxy variables of the system
    #[default]
    System,
    /// always direct, also when the system has a proxy
    Off,
    Manual(ProxyUrl),
}

/// Check a proxy address strictly: `http://`, `https://` or `socks5://`, then
/// host:port. No user or password, no path. A slash at the end is fine.
pub fn parse(input: &str) -> Result<ProxyUrl, &'static str> {
    let s = input.trim();
    if s.is_empty() {
        return Err(lang::tr!("Fill in the address of the proxy"));
    }
    if s.len() > MAX_URL || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(lang::tr!("The address is too long or has spaces in it"));
    }
    let lower = s.to_ascii_lowercase();
    let (scheme, rest) = [Scheme::Http, Scheme::Https, Scheme::Socks5]
        .into_iter()
        .find_map(|sc| lower.strip_prefix(sc.prefix()).map(|r| (sc, r)))
        .ok_or(lang::tr!("Start with http://, https:// or socks5://"))?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains('@') {
        return Err(lang::tr!("A user name and password are not supported"));
    }
    if rest.contains(['/', '?', '#']) {
        return Err(lang::tr!("Only host:port, no path"));
    }
    let (host, port) = split_host_port(rest)?;
    Ok(ProxyUrl { scheme, host, port })
}

fn split_host_port(s: &str) -> Result<(String, u16), &'static str> {
    let (host, port) = if let Some(after) = s.strip_prefix('[') {
        // [ipv6]:port
        let (ip, port) = after
            .split_once("]:")
            .ok_or(lang::tr!("Add the port, like [::1]:1080"))?;
        ip.parse::<std::net::Ipv6Addr>()
            .map_err(|_| lang::tr!("Not a valid IPv6 address"))?;
        (format!("[{ip}]"), port)
    } else {
        let (host, port) = s.rsplit_once(':').ok_or(lang::tr!("Add the port, like host:8080"))?;
        if !host_ok(host) {
            return Err(lang::tr!("Not a valid host name"));
        }
        (host.to_owned(), port)
    };
    if port.is_empty() || port.len() > 5 || !port.chars().all(|c| c.is_ascii_digit()) {
        return Err(lang::tr!("The port is a number from 1 to 65535"));
    }
    match port.parse::<u16>() {
        Ok(p) if p > 0 => Ok((host, p)),
        _ => Err(lang::tr!("The port is a number from 1 to 65535")),
    }
}

/// a dns name or ipv4: labels of letters, digits and '-', not at the edges
fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

static CURRENT: RwLock<Proxy> = RwLock::new(Proxy::System);

/// The choice for every client made from now on.
pub fn set(p: Proxy) {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = p;
}

pub fn current() -> Proxy {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The own proxy of the user, None when it is the system one or none at all.
pub fn manual() -> Option<ProxyUrl> {
    match current() {
        Proxy::Manual(u) => Some(u),
        _ => None,
    }
}

/// own machine never through the proxy (a local assistant, a local dav server)
const LOCAL: &str = "localhost,127.0.0.1,::1";

/// The builder with the proxy of the user. System leaves it as reqwest has it.
pub fn apply(b: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    apply_with(b, &current())
}

fn apply_with(b: reqwest::ClientBuilder, p: &Proxy) -> reqwest::ClientBuilder {
    match p {
        Proxy::System => b,
        Proxy::Off => b.no_proxy(),
        Proxy::Manual(u) => match reqwest::Proxy::all(u.for_reqwest()) {
            Ok(proxy) => b.proxy(proxy.no_proxy(reqwest::NoProxy::from_string(LOCAL))),
            // parse() checked it, reqwest takes every address it lets through. If not:
            // no proxy at all is better than a client that never works
            Err(_) => b.no_proxy(),
        },
    }
}

/// A plain client with the proxy of the user.
pub fn client() -> reqwest::Result<reqwest::Client> {
    apply(reqwest::Client::builder()).build()
}

/// The socks5 proxy the mail connections go through, None: direct.
pub fn mail_route(p: &Proxy) -> Option<(String, u16)> {
    match p {
        Proxy::Manual(u) if u.scheme == Scheme::Socks5 => Some((u.bare_host().to_owned(), u.port)),
        _ => None,
    }
}

/// A tcp connection to a mail server (imap, pop3): over the socks5 proxy when the
/// user set one, else direct. The server name goes to the proxy as is.
pub async fn connect_tcp(host: &str, port: u16) -> std::io::Result<tokio::net::TcpStream> {
    let tcp = match mail_route(&current()) {
        None => tokio::net::TcpStream::connect((host, port)).await?,
        Some((ph, pp)) => {
            let s = tokio_socks::tcp::Socks5Stream::connect((ph.as_str(), pp), (host, port))
                .await
                .map_err(|e| std::io::Error::other(format!("socks5 proxy: {e}")))?;
            s.into_inner()
        }
    };
    keep_alive(&tcp);
    Ok(tcp)
}

/// A laptop that slept or changed of network leaves a connection that looks open and
/// never answers. With this the system finds out in about two minutes and closes it.
pub fn keep_alive(tcp: &tokio::net::TcpStream) {
    let k = socket2::TcpKeepalive::new()
        .with_time(std::time::Duration::from_secs(60))
        .with_interval(std::time::Duration::from_secs(15));
    // no logger in this crate, and the connection works without it too
    let _ = socket2::SockRef::from(tcp).set_tcp_keepalive(&k);
}

/// Flags for the chromium/edge of the session: none for System (it reads the
/// system proxy itself).
pub fn browser_args(p: &Proxy) -> Vec<String> {
    match p {
        Proxy::System => Vec::new(),
        Proxy::Off => vec!["--no-proxy-server".into()],
        // chromium keeps localhost direct by itself
        Proxy::Manual(u) => vec![format!("--proxy-server={}", u.text())],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_addresses_parse() {
        let u = parse(" http://proxy.example.com:8080/ ").unwrap();
        assert_eq!(u.scheme, Scheme::Http);
        assert_eq!(u.text(), "http://proxy.example.com:8080");
        let u = parse("SOCKS5://10.0.0.1:1080").unwrap();
        assert_eq!(u.text(), "socks5://10.0.0.1:1080");
        assert_eq!(u.for_reqwest(), "socks5h://10.0.0.1:1080");
        let u = parse("https://[::1]:3128").unwrap();
        assert_eq!(u.host, "[::1]");
        assert_eq!(u.bare_host(), "::1");
    }

    #[test]
    fn bad_addresses_are_refused() {
        for bad in [
            "",
            "proxy:8080",
            "ftp://proxy:21",
            "socks4://p:1080",
            "http://user:pw@proxy:8080",
            "http://proxy",
            "http://proxy:0",
            "http://proxy:65536",
            "http://proxy:80a",
            "http://proxy:8080/path",
            "http://proxy:8080?x=1",
            "http://pro xy:8080",
            "http://-bad.host:8080",
            "http://a..b:8080",
            "http://[zz]:8080",
            "http://[::1]",
            "http://\u{0}x:80",
        ] {
            assert!(parse(bad).is_err(), "{bad} should fail");
        }
        assert!(parse(&format!("http://{}:80", "a".repeat(400))).is_err());
    }

    #[test]
    fn mail_connections_have_keepalive() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let tcp = tokio::net::TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
            assert!(!socket2::SockRef::from(&tcp).keepalive().unwrap());
            keep_alive(&tcp);
            assert!(socket2::SockRef::from(&tcp).keepalive().unwrap());
        });
    }

    #[test]
    fn mail_only_goes_over_socks() {
        assert_eq!(mail_route(&Proxy::System), None);
        assert_eq!(mail_route(&Proxy::Off), None);
        let http = Proxy::Manual(parse("http://p:3128").unwrap());
        assert_eq!(mail_route(&http), None);
        let socks = Proxy::Manual(parse("socks5://[::1]:1080").unwrap());
        assert_eq!(mail_route(&socks), Some(("::1".into(), 1080)));
    }

    #[test]
    fn browser_flags_follow_the_choice() {
        assert!(browser_args(&Proxy::System).is_empty());
        assert_eq!(browser_args(&Proxy::Off), vec!["--no-proxy-server"]);
        let m = Proxy::Manual(parse("socks5://p:1080").unwrap());
        assert_eq!(browser_args(&m)[0], "--proxy-server=socks5://p:1080");
    }

    #[test]
    fn set_and_current() {
        set(Proxy::Off);
        assert_eq!(current(), Proxy::Off);
        set(Proxy::System);
        assert_eq!(current(), Proxy::System);
    }

    #[test]
    fn clients_build_for_every_choice() {
        for p in [
            Proxy::System,
            Proxy::Off,
            Proxy::Manual(parse("http://p:3128").unwrap()),
            Proxy::Manual(parse("socks5://p:1080").unwrap()),
        ] {
            assert!(apply_with(reqwest::Client::builder(), &p).build().is_ok());
        }
    }
}
