// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Phishing warnings, in Settings > Privacy & security: a link whose text says an other
//! site than where it goes, a sender domain that only looks like a known one, and a
//! bar on mail from outside the own organisation. All guesses on the mail itself,
//! nothing is asked to a server.

use lang::tr;
use gpui::{Context, Div, ParentElement as _, Styled as _, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// second level parts of a country domain, like co.uk and com.au: the site is one
/// label more there
const SECOND: &[&str] = &["co", "com", "org", "net", "gov", "ac", "edu"];

/// what phishing mail mostly pretends to be, next to the own domain
const BRANDS: &[&str] = &[
    "microsoft.com", "office.com", "outlook.com", "live.com", "office365.com",
    "sharepoint.com", "paypal.com", "apple.com", "icloud.com", "google.com",
    "gmail.com", "amazon.com", "linkedin.com", "facebook.com", "instagram.com",
    "netflix.com", "dropbox.com", "docusign.com", "adobe.com", "dhl.com", "ups.com",
    "fedex.com", "bpost.be", "postnl.nl", "kbc.be", "belfius.be", "ing.be",
    "argenta.be", "bnpparibasfortis.be", "itsme.be", "mijnoverheid.nl", "digid.nl",
];

/// free mail: no organisation behind it, so no "external" bar there
const CONSUMER: &[&str] = &[
    "outlook.com", "hotmail.com", "live.com", "msn.com", "gmail.com", "googlemail.com",
    "yahoo.com", "ymail.com", "icloud.com", "me.com", "aol.com", "proton.me",
    "protonmail.com", "gmx.com", "gmx.net", "telenet.be", "skynet.be", "proximus.be",
];

/// endings of a file or a program name, "report.pdf" and "Node.js" are no site
const FILE_ENDS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "txt", "csv", "rtf",
    "zip", "rar", "gz", "tgz", "exe", "msi", "dmg", "apk", "js", "ts", "py", "rs", "json",
    "xml", "html", "htm", "php", "aspx", "png", "jpg", "jpeg", "gif", "svg", "webp", "mp3",
    "mp4", "mov", "wav", "ics", "eml", "msg", "vcf", "jar", "iso", "bak", "log", "md",
];

/// the click counters of the mailing tools: a newsletter link that says the site of
/// the shop goes over these, that is no phishing
const CLICK_TRACKERS: &[&str] = &[
    "sendgrid.net", "list-manage.com", "mandrillapp.com", "mcsv.net", "hubspotlinks.com",
    "hubspotemail.net", "hs-sites.com", "mailgun.org", "sparkpostmail.com", "rs6.net",
    "exacttarget.com", "awstrack.me", "mailjet.com", "sendibt2.com", "sendibt3.com",
    "mjt.lu", "klclick.com", "klclick1.com", "ctrk.klclick.com", "cmail19.com",
    "cmail20.com", "createsend.com", "mailchimpapp.net", "substack.com",
];

/// The site of a host: the last two labels, three for co.uk and the like.
pub(crate) fn site(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    let take = if n >= 3 && labels[n - 1].len() == 2 && SECOND.contains(&labels[n - 2]) {
        3
    } else {
        2
    };
    labels[n.saturating_sub(take)..].join(".")
}

/// The domain a link text shows, when the text is one: "www.bank.be", "https://bank.be/x".
/// A sentence or a name is no domain.
pub(crate) fn shown_domain(text: &str) -> Option<String> {
    // what nobody sees is not part of the name: "paypal<200b>.com" looks like paypal.com
    let t: String = text.chars().filter(|c| !unseen(*c)).collect();
    let t = t.trim().to_lowercase();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let t = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(&t);
    let host = t.split(['/', '?', '#', ':']).next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let labels: Vec<&str> = host.split('.').collect();
    let tld = labels.last()?;
    let ok = labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && !FILE_ENDS.contains(tld);
    if !ok {
        return None;
    }
    if host.is_ascii() {
        return Some(host.to_owned());
    }
    // letters of an other alphabet: the xn-- name is the real one, a cyrillic a is no a.
    // A real name with an accent is the same as its link this way
    host_of(&format!("https://{host}"))
}

/// Characters nobody sees, or that only turn the text: all that unicode calls
/// Default_Ignorable_Code_Point (DerivedCoreProperties.txt).
fn unseen(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff0}'..='\u{fff8}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}')
}

fn host_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    u.host_str().map(str::to_ascii_lowercase)
}

/// The link text says one site and the link (after Safe Links and the like) goes to
/// an other one: (what it says, where it goes).
pub(crate) fn misleading(text: &str, url: &str) -> Option<(String, String)> {
    let shown = shown_domain(text)?;
    let real = host_of(&crate::views::link_unwrap::unwrap(url).0)?;
    let real_bare = real.strip_prefix("www.").unwrap_or(&real).to_owned();
    let real_site = site(&real_bare);
    if CLICK_TRACKERS.contains(&real_site.as_str()) {
        return None;
    }
    (site(&shown) != real_site).then_some((shown, real_bare))
}

/// The same for a link of a html mail: any <a> to `url` with a text that says an other
/// site. The html is read like a browser does it, so a address written in a odd way is
/// the same address.
fn misleading_in(html: &str, url: &str) -> Option<(String, String)> {
    let plain = |u: &str| u.trim().trim_end_matches('/').to_owned();
    let (want, bare) = (url::Url::parse(url.trim()).ok(), plain(url));
    richtext::link_texts(html)
        .into_iter()
        .filter(|(href, _)| plain(href) == bare || (want.is_some() && url::Url::parse(href.trim()).ok() == want))
        .find_map(|(_, text)| misleading(&text, url))
}

/// Look-alike letters made the same: rn is m, 0 is o, 1 and i are l, vv is w.
fn skeleton(s: &str) -> String {
    let s = s.to_ascii_lowercase().replace("rn", "m").replace("vv", "w");
    s.chars()
        .map(|c| match c {
            '0' => 'o',
            '1' | 'i' => 'l',
            '3' => 'e',
            '5' => 's',
            c => c,
        })
        .collect()
}

/// One letter added, gone or changed.
fn one_off(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    match a.len().abs_diff(b.len()) {
        0 => a.iter().zip(&b).filter(|(x, y)| x != y).count() == 1,
        1 => {
            let (long, short) = if a.len() > b.len() { (&a, &b) } else { (&b, &a) };
            (0..long.len()).any(|i| {
                long.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, c)| c).eq(short.iter())
            })
        }
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lookalike {
    /// letters of an other alphabet (xn--), they can look exactly like latin ones
    Punycode,
    /// looks like this real domain
    Like(String),
}

/// The first label and the rest: ("paypal", "com"), ("bbc", "co.uk").
fn name_and_end(site: &str) -> (&str, &str) {
    site.split_once('.').unwrap_or((site, ""))
}

/// `s` looks like the real site `real`: the same name with look-alike letters, or one
/// letter off with the same ending. Short names are too often a real other site.
fn looks_like(s: &str, real: &str) -> bool {
    let ((name, end), (rname, rend)) = (name_and_end(s), name_and_end(real));
    let same_look = name != rname && skeleton(name) == skeleton(rname);
    let typo = end == rend && name.len().min(rname.len()) >= 6 && one_off(name, rname);
    same_look || typo
}

/// A sender domain that only looks like the own one or a known brand.
pub(crate) fn lookalike(domain: &str, own: &[String]) -> Option<Lookalike> {
    let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let s = site(&d);
    let own: Vec<String> = own.iter().map(|o| site(o)).collect();
    // the real ones themselves, also an own domain with special letters
    if own.contains(&s) || BRANDS.contains(&s.as_str()) || CONSUMER.contains(&s.as_str()) {
        return None;
    }
    if d.split('.').any(|l| l.starts_with("xn--")) {
        return Some(Lookalike::Punycode);
    }
    // free mail as own domain: gmail.com is in the brands already, one letter off of
    // it is a real other provider (email.com)
    let like_own = own
        .iter()
        .filter(|o| !CONSUMER.contains(&o.as_str()))
        .find(|o| looks_like(&s, o));
    let like_brand = || BRANDS.iter().find(|b| looks_like(&s, b)).map(|b| (*b).to_owned());
    like_own.cloned().or_else(like_brand).map(Lookalike::Like)
}

/// Mail from outside the own organisation. Never for free mail addresses, there is
/// no organisation, and never without an own domain to compare with.
pub(crate) fn is_external(domain: &str, own: &[String]) -> bool {
    let own: Vec<String> = own
        .iter()
        .map(|o| site(o))
        .filter(|o| !CONSUMER.contains(&o.as_str()))
        .collect();
    !own.is_empty() && !domain.is_empty() && !own.contains(&site(domain))
}

fn domain_of(address: &str) -> Option<String> {
    let a = mail::bare_address(address).unwrap_or(address);
    a.rsplit_once('@').map(|(_, d)| d.trim().to_ascii_lowercase()).filter(|d| d.contains('.'))
}

impl Shell {
    fn own_domains(&self, account: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut all = self.own_addresses(account);
        // the main account also before its session is there (offline, demo)
        if account == crate::accounts::PRIMARY
            && let Some(a) = &self.settings.general.account
        {
            all.push(a.clone());
        }
        for a in all {
            if let Some(d) = domain_of(&a)
                && !out.contains(&d)
            {
                out.push(d);
            }
        }
        out
    }

    /// A link from the reader: first the check on a text that says an other site.
    pub(crate) fn open_mail_link(&mut self, url: &str, cx: &mut Context<Self>) {
        self.open_shown_link("", url, cx);
    }

    /// The same when the text that was clicked is known.
    pub(crate) fn open_shown_link(&mut self, text: &str, url: &str, cx: &mut Context<Self>) {
        let html = self.body.as_ref().and_then(|b| b.html.clone());
        let clicked = misleading(text, url).filter(|_| self.settings.privacy.warn_links);
        if let Some((shown, real)) = clicked.or_else(|| self.link_mismatch(url, html.as_deref())) {
            let url = url.to_owned();
            self.ask(
                tr!("This link does not go to {shown}", shown = shown),
                tr!(
                    "The text of the link says {shown}, but it opens {real}. Phishing mail \
                     does this to look trusted. Only open it when you are sure of the sender.", shown = shown, real = real),
                tr!("Open anyway"),
                true,
                move |s, cx| s.open_link(&url, cx),
                cx,
            );
            return;
        }
        self.open_link(url, cx);
    }

    /// (what the link text says, where it goes) when they are not the same site and the
    /// warning is on.
    pub(crate) fn link_mismatch(&self, url: &str, html: Option<&str>) -> Option<(String, String)> {
        if !self.settings.privacy.warn_links {
            return None;
        }
        misleading_in(html?, url)
    }

    /// The look-alike and external bars above a mail, in that order.
    pub(crate) fn sender_safety_bars(&self, from: &str, p: &Palette) -> Vec<Div> {
        self.safety_bars_for(&self.active_id, from, p)
    }

    /// The warnings of a mail in its own window. `failed`: the server could not confirm
    /// the sender. No buttons, those are in the toolbar of that window.
    pub(crate) fn window_warnings(&self, account: &str, from: &str, failed: bool, p: &Palette) -> Vec<Div> {
        let mut out = Vec::new();
        if failed {
            out.push(bar(
                IconName::TriangleAlert,
                tr!("Unverified sender"),
                tr!("The mail server could not confirm this mail comes from who it says. Be careful \
                 with links, attachments and requests for money or passwords.")
                    .to_owned(),
                p.danger,
                p,
            ));
        }
        out.extend(self.safety_bars_for(account, from, p));
        out
    }

    fn safety_bars_for(&self, account: &str, from: &str, p: &Palette) -> Vec<Div> {
        let v = self.settings.privacy;
        let Some(domain) = domain_of(from) else {
            return Vec::new();
        };
        let own = self.own_domains(account);
        let mut out = Vec::new();
        let look = v.warn_lookalike.then(|| lookalike(&domain, &own)).flatten();
        if let Some(l) = &look {
            let text = match l {
                Lookalike::Punycode => tr!(
                    "The sender domain {domain} has letters that are not plain a to z. Some look \
                     exactly like normal ones. Check it before you click or answer.", domain = domain),
                Lookalike::Like(real) => tr!(
                    "The sender domain {domain} looks like {real}, but it is not. Phishing mail \
                     often uses a name like this.", domain = domain, real = real),
            };
            out.push(bar(IconName::TriangleAlert, tr!("Look-alike sender"), text, p.danger, p));
        }
        // the look-alike bar says it already, louder
        if look.is_none() && v.external_banner && is_external(&domain, &own) {
            out.push(bar(
                IconName::Info,
                tr!("External sender"),
                tr!("This mail comes from {domain}, outside your organisation.", domain = domain),
                p.border,
                p,
            ));
        }
        out
    }
}

fn bar(icon: IconName, title: &str, text: String, edge: gpui::Hsla, p: &Palette) -> Div {
    h_flex()
        .gap_3()
        .items_start()
        .px_3()
        .py_2()
        .border_1()
        .border_color(edge)
        .rounded_md()
        .child(div().text_color(if edge == p.danger { p.danger } else { p.muted }).child(icon))
        .child(
            v_flex()
                .min_w_0()
                .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(title.to_owned()))
                .child(div().text_sm().text_color(p.muted).child(text)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_hidden_or_foreign_letters_is_still_a_name() {
        assert_eq!(shown_domain("paypal\u{200b}.com").as_deref(), Some("paypal.com"));
        assert!(misleading("paypal\u{200b}.com", "https://evil.example/").is_some());
        for c in ['\u{034f}', '\u{fe0f}', '\u{3164}', '\u{e0100}', '\u{180e}', '\u{202e}'] {
            let text = format!("pay{c}pal.com");
            assert!(misleading(&text, "https://evil.example/").is_some(), "{:x}", c as u32);
        }
        // the first a is a cyrillic one
        assert!(misleading("p\u{430}ypal.com", "https://evil.example/").is_some());
        // a real name with an accent, and its own link
        assert_eq!(misleading("münchen.de", "https://xn--mnchen-3ya.de/"), None);
        assert_eq!(shown_domain("één zin. En nog een"), None);
    }

    #[test]
    fn the_site_of_a_host() {
        assert_eq!(site("mail.kbc.be"), "kbc.be");
        assert_eq!(site("www.bbc.co.uk"), "bbc.co.uk");
        assert_eq!(site("localhost"), "localhost");
    }

    #[test]
    fn a_link_that_says_an_other_site() {
        assert_eq!(
            misleading("www.kbc.be", "https://kbc-login.example.ru/x"),
            Some(("kbc.be".into(), "kbc-login.example.ru".into()))
        );
        assert_eq!(misleading("https://kbc.be/login", "https://www.kbc.be/nl/login"), None);
        assert_eq!(misleading("Click here", "https://evil.com"), None);
        assert_eq!(misleading("Version 2.0", "https://evil.com"), None);
        assert_eq!(misleading("help.kbc.be", "https://secure.kbc.be"), None);
        // a file, a program, a newsletter link over the click counter
        assert_eq!(misleading("Invoice.pdf", "https://files.vendor.com/x"), None);
        assert_eq!(misleading("Node.js", "https://nodejs.org"), None);
        assert_eq!(misleading("www.shop.be", "https://u123.ct.sendgrid.net/ls/click?x"), None);
    }

    #[test]
    fn the_text_of_a_link_from_the_html() {
        let says = |html: &str, url: &str| misleading_in(html, url).map(|(shown, _)| shown);
        let html = r#"<p><A class="b" HREF="https://x.ru/a?b=1&amp;c=2"><b>www.bank.be</b>&nbsp;</a><abbr>no</abbr></p>"#;
        assert_eq!(says(html, "https://x.ru/a?b=1&c=2").as_deref(), Some("bank.be"));
        assert_eq!(says(html, "https://other.com"), None);
        // the logo link first, then the text one, a > in a title
        let html = r#"<a href="https://x.ru/"><img src="l.png"></a> <a title="a>b" href="https://x.ru">bank.be</a >"#;
        assert_eq!(says(html, "https://x.ru").as_deref(), Some("bank.be"));
        // letters as numbers, with and without the ; and in capitals
        for href in ["https://x&#46;ru/a", "https://x&#x2e;ru/a", "https://&#120.ru/a", "HTTPS://X.RU/a", " https://x.ru/a "] {
            let html = format!("<a href=\"{href}\">bank&#46;be</a>");
            assert_eq!(says(&html, "https://x.ru/a").as_deref(), Some("bank.be"), "{href}");
        }
        // a honest link first does not hide the other one
        let html = r#"<a href="https://x.ru/a">click here</a><a href="https://x.ru/a">bank.be</a>"#;
        assert_eq!(says(html, "https://x.ru/a").as_deref(), Some("bank.be"));
        assert_eq!(says(r#"<a href="https://x.ru/a">x.ru</a>"#, "https://x.ru/a"), None);
    }

    #[test]
    fn look_alike_senders() {
        let own = vec!["contoso.com".to_owned()];
        assert_eq!(lookalike("rnicrosoft.com", &own), Some(Lookalike::Like("microsoft.com".into())));
        assert_eq!(lookalike("paypa1.com", &own), Some(Lookalike::Like("paypal.com".into())));
        assert_eq!(lookalike("contosso.com", &own), Some(Lookalike::Like("contoso.com".into())));
        assert_eq!(lookalike("mail.xn--pple-43d.com", &own), Some(Lookalike::Punycode));
        assert_eq!(lookalike("mail.contoso.com", &own), None);
        assert_eq!(lookalike("microsoft.com", &own), None);
        assert_eq!(lookalike("example.org", &own), None);
        assert_eq!(lookalike("ups.de", &own), None);
        // a real other provider, one letter from gmail.com
        assert_eq!(lookalike("email.com", &own), None);
        assert_eq!(lookalike("paypal.de", &own), None);
        // free mail or a short name as own domain gives no red bar on real sites
        let gmail = vec!["gmail.com".to_owned()];
        assert_eq!(lookalike("email.com", &gmail), None);
        assert_eq!(lookalike("mail.com", &gmail), None);
        assert_eq!(lookalike("cloud.com", &own), None);
        assert_eq!(lookalike("kbo.be", &["kbc.be".to_owned()]), None);
        // an own domain with special letters is no warning
        assert_eq!(lookalike("mail.xn--mnchen-3ya.de", &["xn--mnchen-3ya.de".to_owned()]), None);
    }

    #[test]
    fn external_only_against_an_own_organisation() {
        let work = vec!["contoso.com".to_owned()];
        assert!(is_external("fabrikam.com", &work));
        assert!(!is_external("eu.contoso.com", &work));
        assert!(!is_external("fabrikam.com", &["outlook.com".to_owned()]));
        assert!(!is_external("fabrikam.com", &[]));
    }

    #[test]
    fn one_letter_off() {
        assert!(one_off("contoso", "contosso"));
        assert!(one_off("contoso", "contaso"));
        assert!(!one_off("contoso", "contoso"));
        assert!(!one_off("contoso", "cnotsoo"));
    }
}
