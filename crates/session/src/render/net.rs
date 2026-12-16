// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What a mail may load: no local addresses, only pictures and only when asked.

use super::*;

/// Does the html want anything from the internet (images, css)?
pub fn wants_remote(html: &str) -> bool {
    let l = html.to_ascii_lowercase();
    [
        "src=\"http",
        "src='http",
        "src=http",
        "url(http",
        "url('http",
        "url(\"http",
        "background=\"http",
    ]
    .iter()
    .any(|p| l.contains(p))
}

pub(super) fn strip_hints(html: &str) -> String {
    const HINTS: [&str; 6] = [
        "dns-prefetch",
        "preconnect",
        "prefetch",
        "prerender",
        "modulepreload",
        "preload",
    ];
    let mut out = html.to_owned();
    for h in HINTS {
        let lower = out.to_ascii_lowercase();
        if !lower.contains(h) {
            continue;
        }
        let mut next = String::with_capacity(out.len());
        let mut last = 0;
        for (i, _) in lower.match_indices(h) {
            if i < last {
                continue;
            }
            next.push_str(&out[last..i]);
            next.push_str("x-blocked");
            last = i + h.len();
        }
        next.push_str(&out[last..]);
        out = next;
    }
    out
}

/// Is this an address on the internet, not this machine or the local network?
pub(crate) fn public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || v.is_documentation()
                || o[0] == 0
                // shared address space (carrier nat) 100.64.0.0/10
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                // benchmarking 198.18.0.0/15
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                // ietf protocol assignments 192.0.0.0/24
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                // reserved 240.0.0.0/4, broadcast is in there to
                || o[0] >= 240)
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            if let Some(v4) = embedded_v4(v) {
                return public_ip(IpAddr::V4(v4));
            }
            let seg = v.segments();
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                // unique local fc00::/7 and link local fe80::/10
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                // old site local fec0::/10
                || (seg[0] & 0xffc0) == 0xfec0
                // teredo 2001::/32, tunnel can end anywhere so never trust it
                || (seg[0] == 0x2001 && seg[1] == 0)
                // documentation 2001:db8::/32 and 3fff::/20
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
                || (seg[0] & 0xfff0) == 0x3ff0
                // local use nat64 64:ff9b:1::/48, place of the v4 is not fixed
                || (seg[0] == 0x64 && seg[1] == 0xff9b && seg[2] == 1))
        }
    }
}

/// The ipv4 address that sits inside a v6 one, for the forms where it is on a fixed
/// place: v4 compatible ::a.b.c.d, nat64 64:ff9b::/96 and 6to4 2002::/16.
fn embedded_v4(v: std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    let s = v.segments();
    let v4 = |hi: u16, lo: u16| {
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        std::net::Ipv4Addr::new(a, b, c, d)
    };
    if s[..6].iter().all(|&x| x == 0) {
        // also :: and ::1, they become 0.0.0.x and the v4 check refuses them
        return Some(v4(s[6], s[7]));
    }
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6].iter().all(|&x| x == 0) {
        return Some(v4(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        // 6to4, v4 is in bits 16..48
        return Some(v4(s[1], s[2]));
    }
    None
}

/// May the online renderer load this url? https and http to public hosts only. A name
/// is resolved first, a name that points into the local network is refused too.
pub(super) async fn allowed(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    match u.scheme() {
        "data" | "blob" => return true,
        "http" | "https" => {}
        _ => return false,
    }
    let port = u.port_or_known_default().unwrap_or(443);
    match u.host() {
        Some(url::Host::Ipv4(ip)) => public_ip(ip.into()),
        Some(url::Host::Ipv6(ip)) => public_ip(ip.into()),
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            let local_name = d == "localhost"
                || [
                    ".localhost",
                    ".local",
                    ".lan",
                    ".internal",
                    ".home",
                    ".corp",
                ]
                .iter()
                .any(|s| d.ends_with(s))
                || !d.contains('.');
            if local_name {
                return false;
            }
            let lookup = tokio::time::timeout(
                Duration::from_secs(3),
                tokio::net::lookup_host((d.as_str(), port)),
            )
            .await;
            match lookup {
                Ok(Ok(addrs)) => {
                    let ips: Vec<_> = addrs.map(|a| a.ip()).collect();
                    !ips.is_empty() && ips.into_iter().all(public_ip)
                }
                _ => false,
            }
        }
        None => false,
    }
}

/// Only what draws the mail goes out: pictures, their css and fonts. No page loads
/// (a meta refresh to a other site), no beacons, fetches or pings.
pub(super) fn wanted_type(resource_type: &str) -> bool {
    matches!(resource_type, "Image" | "Stylesheet" | "Font" | "Media")
}

/// Let a paused request go on, or stop it.
pub(super) async fn decide(cdp: &Cdp, ev: crate::cdp::CdpEvent) {
    let Some(id) = ev.params["requestId"].as_str() else {
        return;
    };
    let url = ev.params["request"]["url"].as_str().unwrap_or_default();
    let kind = ev.params["resourceType"].as_str().unwrap_or_default();
    let session = ev.session_id.as_deref();
    let ok = wanted_type(kind) && allowed(url).await;
    let (method, params) = if ok {
        ("Fetch.continueRequest", json!({ "requestId": id }))
    } else {
        tracing::debug!("render request blocked");
        (
            "Fetch.failRequest",
            json!({ "requestId": id, "errorReason": "BlockedByClient" }),
        )
    };
    if let Err(e) = cdp.call(method, params, session).await {
        tracing::debug!("render request decision: {e:#}");
    }
}
