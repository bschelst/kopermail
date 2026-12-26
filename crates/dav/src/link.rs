// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Addresses: https only (plain http just for the own pc), hrefs of the server made
//! absolute, and only followed when they stay on the site of the server.

use url::Url;

use crate::{DavError, Result};

const MAX_URL: usize = 2048;

/// localhost, 127.x and ::1: a server on this pc, there http is fine (radicale, a tunnel)
pub fn is_local(u: &Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// An address the user typed or the server gave: parsed and checked.
pub fn check(u: &Url) -> Result<()> {
    if u.as_str().len() > MAX_URL {
        return Err(DavError::BadUrl("too long".into()));
    }
    if u.host().is_none() {
        return Err(DavError::BadUrl("no server in it".into()));
    }
    if !u.username().is_empty() || u.password().is_some() {
        // a password in the address ends up in logs, the login fields are for that
        return Err(DavError::BadUrl("no user or password in the address please".into()));
    }
    match u.scheme() {
        "https" => Ok(()),
        "http" if is_local(u) => Ok(()),
        "http" => Err(DavError::BadUrl("only https, plain http sends the password open".into())),
        s => Err(DavError::BadUrl(format!("{s} is no web address"))),
    }
}

/// What the user typed: "dav.example.com", "https://x/dav/" or an http one on localhost.
pub fn parse_typed(s: &str) -> Result<Url> {
    let s = s.trim();
    if s.is_empty() || s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DavError::BadUrl("type a server address".into()));
    }
    let with_scheme = if s.contains("://") {
        s.to_owned()
    } else {
        format!("https://{s}")
    };
    let u = Url::parse(&with_scheme).map_err(|e| DavError::BadUrl(e.to_string()))?;
    check(&u)?;
    Ok(u)
}

/// Names where everybody can take an own one under it: alice.synology.me and
/// mallory.synology.me have nothing to do with each other. The usual ones for a server at
/// home and for hosting, not the full public suffix list.
const SHARED: &[&str] = &[
    "synology.me", "myds.me", "dscloud.me", "dscloud.biz", "dsmynas.com", "familyds.com", "i234.me",
    "diskstation.me", "quickconnect.to", "myqnapcloud.com", "myfritz.net", "duckdns.org", "ddns.net",
    "ddnsfree.com", "dynu.net", "dynv6.net", "dyndns.org", "dyndns.info", "freeddns.org", "freemyip.com",
    "hopto.org", "zapto.org", "sytes.net", "myftp.org", "no-ip.org", "no-ip.biz", "no-ip.info", "spdns.de",
    "spdns.org", "goip.de", "selfhost.eu", "mooo.com", "nsupdate.info", "ts.net", "nip.io", "sslip.io",
    "ngrok.io", "ngrok.app", "ngrok-free.app", "trycloudflare.com", "workers.dev", "pages.dev", "fly.dev",
    "onrender.com", "herokuapp.com", "azurewebsites.net", "cloudapp.net", "cloudfront.net", "web.app",
    "netlify.app", "vercel.app", "github.io", "gitlab.io", "nohost.me", "noho.st", "ynh.fr", "your-server.de",
    "your-storageshare.de", "home-webserver.de", "homeip.net", "onthewifi.com", "servehttp.com",
];

/// The site of a host: its last two labels (three for a short one like co.uk). Rough,
/// but enough to let icloud go from caldav.icloud.com to p12-caldav.icloud.com.
fn site(host: &str) -> String {
    let labels: Vec<&str> = host.trim_end_matches('.').split('.').collect();
    let n = labels.len();
    if n <= 2 {
        return host.to_ascii_lowercase();
    }
    let short_second = labels[n - 2].len() <= 3 && labels[n - 1].len() == 2;
    let keep = if short_second { 3 } else { 2 };
    let of = |keep: usize| labels[n.saturating_sub(keep)..].join(".").to_ascii_lowercase();
    let site = of(keep);
    if SHARED.contains(&site.as_str()) { of(keep + 1) } else { site }
}

/// Do two addresses belong to the same server site? Only then a href or redirect is
/// followed: the password should not travel to some other site.
pub fn same_site(a: &Url, b: &Url) -> bool {
    match (a.host(), b.host()) {
        (Some(url::Host::Domain(x)), Some(url::Host::Domain(y))) => site(x) == site(y),
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// A href from a multistatus (mostly a path) against the address that was asked.
pub fn join(base: &Url, href: &str) -> Result<Url> {
    if href.len() > MAX_URL || href.chars().any(char::is_control) {
        return Err(DavError::Invalid("bad href".into()));
    }
    let u = base
        .join(href.trim())
        .map_err(|e| DavError::Invalid(format!("bad href: {e}")))?;
    check(&u)?;
    if !same_site(base, &u) {
        return Err(DavError::Invalid("the server points to an other site".into()));
    }
    Ok(u)
}

/// A collection address always ends in a slash, else a join drops its last part.
pub fn as_dir(u: &Url) -> Url {
    let mut d = u.clone();
    if !d.path().ends_with('/') {
        let p = format!("{}/", d.path());
        d.set_path(&p);
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_only_except_local() {
        assert!(parse_typed("dav.example.com").is_ok());
        assert_eq!(parse_typed("dav.example.com").map(|u| u.scheme().to_owned()).ok().as_deref(), Some("https"));
        assert!(parse_typed("http://dav.example.com").is_err());
        assert!(parse_typed("http://localhost:5232/").is_ok());
        assert!(parse_typed("http://127.0.0.1:5232/").is_ok());
        assert!(parse_typed("http://[::1]:5232/").is_ok());
        assert!(parse_typed("ftp://x.org").is_err());
        assert!(parse_typed("https://me:pw@x.org").is_err());
        assert!(parse_typed("").is_err());
        assert!(parse_typed("a b").is_err());
    }

    #[test]
    fn hrefs_stay_on_the_site() {
        let base = Url::parse("https://caldav.icloud.com/").unwrap_or_else(|_| unreachable!());
        assert!(join(&base, "/123/principal/").is_ok());
        assert!(join(&base, "https://p42-caldav.icloud.com/123/calendars/").is_ok());
        assert!(join(&base, "https://evil.example/").is_err());
        assert!(join(&base, "http://p42-caldav.icloud.com/").is_err());
        let uk = Url::parse("https://dav.shop.co.uk/").unwrap_or_else(|_| unreachable!());
        assert!(join(&uk, "https://other.co.uk/").is_err());
        assert!(join(&uk, "https://x.shop.co.uk/").is_ok());
        let nas = Url::parse("https://alice.synology.me/").unwrap_or_else(|_| unreachable!());
        assert!(join(&nas, "https://mallory.synology.me/").is_err());
        assert!(join(&nas, "https://dav.alice.synology.me/").is_ok());
    }

    #[test]
    fn dirs_end_in_a_slash() {
        let u = Url::parse("https://x.org/dav/cal").unwrap_or_else(|_| unreachable!());
        assert_eq!(as_dir(&u).as_str(), "https://x.org/dav/cal/");
        assert_eq!(as_dir(&as_dir(&u)).as_str(), "https://x.org/dav/cal/");
    }
}
