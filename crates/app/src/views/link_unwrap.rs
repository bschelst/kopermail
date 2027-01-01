// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The real target of a "protected" link, like outlook shows it on hover: Safe Links
//! of Microsoft, urldefense of Proofpoint (v2 and v3) and the redirect of Google. A
//! click still opens the wrapped link, so the check at click time stays.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{Div, FontWeight, ParentElement as _, SharedString, Styled as _, div};
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::assets::IconName;

use crate::theme::Palette;

/// a wrapper in a wrapper in a wrapper is the most we follow
const MAX_DEPTH: usize = 3;
/// longer than this: cut in the middle
const SHOW_MAX: usize = 90;

/// Percent decoding; None for a broken %xx or text that is no utf-8.
fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The value of `key` in the query of `url`, decoded.
fn query_param(url: &url::Url, key: &str) -> Option<String> {
    url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

/// One level of unwrapping, None when `link` is no known wrapper.
fn unwrap_once(link: &str) -> Option<String> {
    let u = url::Url::parse(link).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if host.ends_with(".safelinks.protection.outlook.com") {
        return query_param(&u, "url");
    }
    if host == "urldefense.proofpoint.com" || host == "urldefense.com" {
        let path = u.path();
        if path.starts_with("/v2/url") {
            // "-" stands for "%" and "_" for "/"
            let raw = query_param(&u, "u")?;
            return decode(&raw.replace('-', "%").replace('_', "/"));
        }
        if let Some(rest) = link.split_once("/v3/__").map(|x| x.1) {
            return rest.split_once("__;").map(|(target, _)| target.to_owned());
        }
        return None;
    }
    if (host == "www.google.com" || host == "google.com") && u.path() == "/url" {
        return query_param(&u, "q").or_else(|| query_param(&u, "url"));
    }
    None
}

fn safe_scheme(link: &str) -> bool {
    url::Url::parse(link).is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "mailto"))
}

/// The real target and whether it was wrapped. A target that is no http, https or
/// mailto link (javascript: and the like) gives the link as it came.
pub(crate) fn unwrap(link: &str) -> (String, bool) {
    let mut now = link.trim().to_owned();
    let mut wrapped = false;
    for _ in 0..MAX_DEPTH {
        match unwrap_once(&now) {
            Some(next) if safe_scheme(&next) => {
                now = next;
                wrapped = true;
            }
            _ => break,
        }
    }
    if wrapped { (now, true) } else { (link.to_owned(), false) }
}

/// The link in three parts for the status bar: before the host, the host, after it;
/// the after part cut in the middle when it is long.
pub(crate) fn parts(link: &str) -> (String, String, String) {
    let Some(u) = url::Url::parse(link).ok().filter(|u| u.host_str().is_some()) else {
        return (String::new(), cut_middle(link, SHOW_MAX), String::new());
    };
    let host = u.host_str().unwrap_or_default().to_owned();
    let (before, after) = match link.find(&host) {
        Some(i) => (link[..i].to_owned(), link[i + host.len()..].to_owned()),
        None => (format!("{}://", u.scheme()), String::new()),
    };
    let room = SHOW_MAX.saturating_sub(before.chars().count() + host.chars().count()).max(16);
    (before, host, cut_middle(&after, room))
}

/// `t` at most `max` chars, the middle out with "…".
pub(crate) fn cut_middle(t: &str, max: usize) -> String {
    let n = t.chars().count();
    if n <= max || max < 5 {
        return t.to_owned();
    }
    let head = (max - 1) / 2;
    let tail = max - 1 - head;
    let a: String = t.chars().take(head).collect();
    let b: String = t.chars().skip(n - tail).collect();
    format!("{a}…{b}")
}

/// The hovered link in the status bar: the host in full colour, the rest muted.
pub(crate) fn status_link(link: &str, p: &Palette) -> Div {
    let (real, wrapped) = unwrap(link);
    let (before, host, after) = parts(&real);
    h_flex()
        .max_w(crate::theme::spx(560.))
        .min_w_0()
        .overflow_hidden()
        .text_color(p.muted)
        .child(div().flex_none().child(SharedString::from(before)))
        .child(
            div()
                .flex_none()
                .text_color(p.text)
                .font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(host)),
        )
        .child(div().min_w_0().truncate().child(SharedString::from(after)))
        .when(wrapped, |d| d.child(div().flex_none().pl_2().text_xs().child(tr!("(protected link)"))))
}

/// "Copy link" (the real target) and "Copy protected link" for the right click on a
/// link; nothing when no link is under the mouse. `copy_does_it`: the plain Copy below
/// takes the link already (no selection), then a second item for the same is only noise
pub(crate) fn link_items(menu: PopupMenu, link: Option<String>, copy_does_it: bool) -> PopupMenu {
    let Some(link) = link else {
        return menu;
    };
    let (real, wrapped) = unwrap(&link);
    let menu = if copy_does_it {
        menu
    } else {
        menu.item(PopupMenuItem::new(tr!("Copy link")).icon(IconName::Link).on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(real.clone()))
        }))
    };
    let menu = if wrapped {
        menu.item(PopupMenuItem::new(tr!("Copy protected link")).icon(IconName::Link).on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(link.clone()))
        }))
    } else {
        menu
    };
    menu.separator()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_links_give_the_target() {
        let l = "https://eur02.safelinks.protection.outlook.com/?url=https%3A%2F%2Fshop.example.com%2Fa%3Fb%3D1&data=05%7C02&reserved=0";
        assert_eq!(unwrap(l), ("https://shop.example.com/a?b=1".into(), true));
    }

    #[test]
    fn proofpoint_v2_and_v3() {
        let v2 = "https://urldefense.proofpoint.com/v2/url?u=https-3A__www.example.com_path&d=DwMF&c=x";
        assert_eq!(unwrap(v2), ("https://www.example.com/path".into(), true));
        let v3 = "https://urldefense.com/v3/__https://news.example.org/x?y=1__;!!abc$";
        assert_eq!(unwrap(v3), ("https://news.example.org/x?y=1".into(), true));
    }

    #[test]
    fn google_redirect_and_nesting() {
        let g = "https://www.google.com/url?q=https://docs.example.com/d&sa=D";
        assert_eq!(unwrap(g).0, "https://docs.example.com/d");
        // safe links around a google redirect
        let nested = "https://nam10.safelinks.protection.outlook.com/?url=https%3A%2F%2Fwww.google.com%2Furl%3Fq%3Dhttps%3A%2F%2Fend.example.com%2F";
        assert_eq!(unwrap(nested), ("https://end.example.com/".into(), true));
    }

    #[test]
    fn bad_input_keeps_the_original() {
        let no_param = "https://eur02.safelinks.protection.outlook.com/?data=1";
        assert_eq!(unwrap(no_param), (no_param.into(), false));
        let js = "https://eur02.safelinks.protection.outlook.com/?url=javascript%3Aalert(1)";
        assert_eq!(unwrap(js), (js.into(), false));
        // double encoded: one level decoded is no url, so it stays as it came
        let double = "https://eur02.safelinks.protection.outlook.com/?url=https%253A%252F%252Fx.example.com";
        assert!(!unwrap(double).1);
        assert_eq!(unwrap("not a link"), ("not a link".into(), false));
        assert_eq!(unwrap("https://plain.example.com/"), ("https://plain.example.com/".into(), false));
        assert_eq!(decode("%zz"), None);
    }

    #[test]
    fn long_links_are_cut_in_the_middle_with_the_host_whole() {
        let long = format!("https://host.example.com/{}", "a".repeat(200));
        let (b, h, a) = parts(&long);
        assert_eq!((b.as_str(), h.as_str()), ("https://", "host.example.com"));
        assert!(a.contains('…') && a.chars().count() <= SHOW_MAX);
        assert_eq!(cut_middle("abcdefghij", 5), "ab…ij");
        assert_eq!(cut_middle("abc", 5), "abc");
    }
}
