// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use super::net::{allowed, wanted_type};
use super::snapshot::{is_bold, is_mono};

#[test]
fn a_huge_mail_is_cut_before_a_row() {
    let small = "<p>hi</p>";
    assert_eq!(trim_for_shot(small, TRIM_AT), (small, false));
    let big = "<tr><td>row</td></tr>".repeat(TRIM_AT / 10);
    let (part, cut) = trim_for_shot(&big, TRIM_AT);
    assert!(cut && part.len() <= TRIM_AT && part.ends_with("</tr>"));
    // the quick look takes a lot less of the same mail
    let (quick, cut) = trim_for_shot(&big, QUICK_TRIM);
    assert!(cut && quick.len() <= QUICK_TRIM && quick.len() > QUICK_TRIM / 2);
    const { assert!(QUICK_TRIM < QUICK_FROM && QUICK_HEIGHT < MAX_HEIGHT) };
    // one long picture without a place to cut: kept whole
    let pic = format!(
        "<img src=\"data:image/png;base64,{}\">",
        "A".repeat(TRIM_AT + 10)
    );
    assert!(!trim_for_shot(&pic, TRIM_AT).1);
}

#[test]
fn link_hints_go() {
    let h = strip_hints(
        "<link REL=preconnect href=x><link rel='dns-prefetch'><link rel=modulepreload>",
    );
    assert!(!h.to_ascii_lowercase().contains("preconnect"));
    assert!(!h.contains("prefetch") && !h.contains("preload"));
}

#[test]
fn text_comes_from_the_snapshot() {
    let snap = json!({
        "strings": ["Hello world", "x", "\"Courier New\", Arial"],
        "documents": [{
            "nodes": {"nodeName": [], "attributes": []},
            "layout": {"nodeIndex": [], "bounds": [], "text": [0, -1], "styles": [[2], []]},
            "textBoxes": {
                "layoutIndex": [0, 0, 1],
                "bounds": [[10, 20, 40, 16], [10, 40, 40, 16], [0, 0, 5, 5]],
                "start": [0, 6, 0],
                "length": [6, 5, 1]
            }
        }]
    });
    let t = text_from_snapshot(&snap, 1000);
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].text, "Hello ");
    assert_eq!(t[1].text, "world");
    assert_eq!(t[1].y, 40.);
    assert!(t[0].mono);
    assert!(!is_mono("Arial, monospace") && !is_mono(""));
    assert!(is_bold("700") && is_bold("bold") && is_bold("600"));
    assert!(!is_bold("400") && !is_bold("normal") && !is_bold(""));
}

#[test]
fn pictures_come_from_the_snapshot() {
    let snap = json!({
        "strings": ["HTML", "IMG", "DIV", "img"],
        "documents": [{
            "nodes": { "nodeName": [0, 1, 2, 3] },
            "layout": {
                "nodeIndex": [0, 1, 2, 3],
                "bounds": [[0, 0, 800, 900], [10, 400, 300, 120], [0, 0, 5, 5], [1, 2, 0, 4]]
            }
        }]
    });
    // the <img>, not the div, and not the one of zero wide
    assert_eq!(
        pictures_from_snapshot(&snap, 1000),
        vec![PictureBox { x: 10., y: 400., w: 300., h: 120. }]
    );
    // below the drawn height it is cut
    assert!(pictures_from_snapshot(&snap, 300).is_empty());
    assert!(pictures_from_snapshot(&json!({}), 1000).is_empty());
}

#[test]
fn links_come_from_one_snapshot() {
    let snap = json!({
        "strings": ["HTML", "A", "href", "https://x.org/a", "DIV", "title", "t"],
        "documents": [{
            "nodes": {
                "nodeName": [0, 1, 4, 1],
                "attributes": [[], [2, 3], [5, 6], [5, 6]]
            },
            "layout": {
                "nodeIndex": [1, 2, 3],
                "bounds": [[10, 20, 100, 16], [0, 0, 50, 50], [1, 2, 3, 4]]
            }
        }]
    });
    let links = links_from_snapshot(&snap, 1000);
    // only the <a> with an href, the second <a> has none
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].url, "https://x.org/a");
    assert_eq!(
        (links[0].x, links[0].y, links[0].w, links[0].h),
        (10., 20., 100., 16.)
    );
    // below the drawn height it is cut
    assert!(links_from_snapshot(&snap, 10).is_empty());
}

#[test]
fn only_picture_requests_go_out() {
    for t in ["Image", "Stylesheet", "Font", "Media"] {
        assert!(wanted_type(t), "{t}");
    }
    for t in [
        "Document",
        "Script",
        "XHR",
        "Fetch",
        "Ping",
        "WebSocket",
        "Other",
        "",
    ] {
        assert!(!wanted_type(t), "{t}");
    }
}

#[test]
fn only_public_addresses() {
    let ip = |s: &str| public_ip(s.parse().unwrap());
    for bad in [
        "127.0.0.1",
        "10.1.2.3",
        "192.168.1.1",
        "172.16.0.1",
        "169.254.169.254",
        "0.0.0.0",
        "100.64.1.1",
        "::1",
        "fe80::1",
        "fd00::1",
        "::ffff:192.168.1.1",
    ] {
        assert!(!ip(bad), "{bad}");
    }
    assert!(ip("8.8.8.8") && ip("2606:4700::1111"));
}

#[test]
fn special_ranges_are_refused() {
    let ip = |s: &str| public_ip(s.parse().unwrap());
    for bad in [
        // ipv4
        "192.0.0.8",
        "240.0.0.1",
        "255.255.255.255",
        "198.18.0.1",
        "198.19.255.255",
        "100.64.0.1",
        "100.127.255.255",
        "224.0.0.1",
        "239.255.255.250",
        // v4 compatible
        "::127.0.0.1",
        "::10.0.0.1",
        "::",
        // nat64 with a local v4
        "64:ff9b::7f00:1",
        "64:ff9b::a9fe:a9fe",
        "64:ff9b:1::808:808",
        // 6to4 with a local v4
        "2002:7f00:1::",
        "2002:c0a8:101::1",
        // teredo and documentation
        "2001::1",
        "2001:0:4136:e378:8000:63bf:3fff:fdd2",
        "2001:db8::1",
        "3fff::1",
        "fec0::1",
    ] {
        assert!(!ip(bad), "{bad}");
    }
    for good in [
        "1.1.1.1",
        "93.184.216.34",
        "2606:4700::1111",
        "2a00:1450:4001::200e",
        "64:ff9b::808:808",
        "2002:808:808::1",
    ] {
        assert!(ip(good), "{good}");
    }
}

#[tokio::test]
async fn local_urls_are_refused() {
    for bad in [
        "http://192.168.1.1/cgi-bin/reboot",
        "http://169.254.169.254/latest",
        "http://[::1]:631/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://localhost:8080/",
        "http://printer/",
        "http://nas.local/",
        "file:///etc/passwd",
        "ftp://x.example/",
    ] {
        assert!(!allowed(bad).await, "{bad}");
    }
    assert!(allowed("data:image/png;base64,AA").await);
}

#[test]
fn remote_content_is_seen() {
    assert!(wants_remote("<img SRC=\"https://t.example/p.gif\">"));
    assert!(wants_remote(
        "<td style=\"background:url(http://x/y.png)\">"
    ));
    assert!(!wants_remote(
        "<img src=\"data:image/png;base64,AA\"> <a href=\"https://x\">x</a>"
    ));
}

#[test]
fn quads_become_boxes() {
    let q: Vec<Value> = [10., 20., 110., 20., 110., 40., 10., 40.]
        .iter()
        .map(|v| json!(v))
        .collect();
    assert_eq!(quad_box(&q), Some((10., 20., 100., 20.)));
    assert_eq!(quad_box(&q[..4]), None);
}
