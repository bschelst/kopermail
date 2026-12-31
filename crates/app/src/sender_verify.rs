// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Verify sender" under the unverified warning (issue 5): what the own server checked
//! and where the mail came from, so the user can judge it before he marks the sender
//! as verified.

use lang::tr;
use gpui::{Context, Div, ParentElement as _, Styled as _, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// The domain of a address, or the text itself when it has no @.
fn domain_of(addr: &str) -> &str {
    addr.rsplit_once('@').map_or(addr, |(_, d)| d)
}

/// Same domain, or one under the other (alerts.example.com and example.com).
fn same_org(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_end_matches('.'), b.trim_end_matches('.'));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    // the parent needs two labels at least, "com" is no org
    let under = |x: &str, y: &str| {
        y.contains('.') && x.strip_suffix(y).is_some_and(|rest| rest.ends_with('.'))
    };
    a == b || under(&a, &b) || under(&b, &a)
}

/// Chars that do not show but change how the text around them looks.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// A check result that means the check went wrong.
fn failed(result: &str) -> bool {
    matches!(result, "fail" | "softfail" | "permerror" | "temperror" | "hardfail")
}

/// What a check result means, in words: "softfail" says nothing to most people. The
/// raw word stays behind it in brackets for who knows it
pub(crate) fn plain_check(method: &str, result: &str) -> String {
    let m = method.to_ascii_lowercase();
    let r = result.to_ascii_lowercase();
    let said = match (m.as_str(), r.as_str()) {
        (_, "pass" | "softpass") => "OK",
        ("spf", "fail" | "hardfail") => tr!("the sending server is not allowed for this domain"),
        ("spf", "softfail") => tr!("the sending server is probably not allowed for this domain"),
        ("dkim", "fail" | "hardfail" | "softfail") => tr!("the signature does not match"),
        ("dmarc", "fail" | "hardfail" | "softfail") => tr!("the mail does not match the rules of the domain"),
        (_, "fail" | "hardfail" | "softfail") => tr!("failed"),
        (_, "none") => tr!("not set up by the sender"),
        (_, "neutral") => tr!("no answer from the domain"),
        (_, "permerror") => tr!("the setup of the sender is broken"),
        (_, "temperror") => tr!("could not be checked just now"),
        _ => return result.to_owned(),
    };
    format!("{said} ({result})")
}

/// "spf fail, dmarc fail" of the server in words, for the line under the warning.
pub(crate) fn plain_reason(reason: &str) -> String {
    reason
        .split(',')
        .filter_map(|part| {
            let part = part.trim();
            // a part without a result stays as the server said it
            let Some((method, result)) = part.split_once(' ') else {
                return (!part.is_empty()).then(|| part.to_owned());
            };
            Some(format!("{}: {}", method.to_ascii_uppercase(), plain_check(method, result.trim())))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// One line of the details: label, value, and red when it is a reason for the warning.
struct Line {
    label: &'static str,
    value: String,
    bad: bool,
}

/// The lines for one mail, without the screen stuff so it can be tested.
fn lines(info: &mail::extras::SenderInfo, from: &str) -> Vec<Line> {
    let from_dom = domain_of(from);
    // the from comes from the mail list, keep hidden and right-to-left chars of the screen
    let shown: String = from.chars().filter(|c| !hidden(*c)).take(200).collect();
    let mut out = vec![Line { label: tr!("From"), value: shown, bad: false }];
    let mailed = info
        .auth
        .mailed_by
        .clone()
        .or_else(|| info.return_path.as_deref().map(|r| domain_of(r).to_owned()));
    if let Some(m) = mailed {
        let bad = !same_org(&m, from_dom);
        let value = if bad { tr!("{domain} (not the domain of the From)", domain = m) } else { m };
        out.push(Line { label: tr!("Sent by"), value, bad });
    }
    match &info.auth.signed_by {
        Some(s) => {
            let bad = !same_org(s, from_dom);
            let value = if bad { tr!("{domain} (not the domain of the From)", domain = s) } else { s.clone() };
            out.push(Line { label: tr!("Signed by"), value, bad });
        }
        None => out.push(Line {
            label: tr!("Signed by"),
            value: tr!("nobody, the mail has no valid signature").into(),
            bad: true,
        }),
    }
    if let Some(r) = info.reply_to.as_deref().filter(|r| !r.eq_ignore_ascii_case(from)) {
        let bad = !same_org(domain_of(r), from_dom);
        out.push(Line { label: tr!("Answers go to"), value: r.to_owned(), bad });
    }
    for (label, result) in &info.auth.checks {
        out.push(Line { label, value: plain_check(label, result), bad: failed(result) });
    }
    if let Some(by) = &info.auth.checked_by {
        out.push(Line { label: tr!("Checked by"), value: by.clone(), bad: false });
    }
    out
}

impl Shell {
    /// Open or close the details of the sender of this mail.
    pub(crate) fn toggle_verify(&mut self, mail: &str, cx: &mut Context<Self>) {
        self.verify_open = if self.verify_open.as_deref() == Some(mail) {
            None
        } else {
            Some(mail.to_owned())
        };
        cx.notify();
    }

    /// The details under the warning, when the user opened them for this mail.
    pub(crate) fn sender_details(
        &self,
        mail: &str,
        addr: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.verify_open.as_deref() != Some(mail) {
            return None;
        }
        let info = &self.invites.get(mail)?.sender_info;
        let mut list = v_flex().gap_1().text_sm();
        for l in lines(info, addr) {
            list = list.child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(div().w(px(110.)).flex_none().text_color(p.muted).child(l.label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(if l.bad { p.danger } else { p.text })
                            .child(l.value),
                    ),
            );
        }
        let (mark, close) = (addr.to_owned(), mail.to_owned());
        let headers_of = mail.to_owned();
        let domain = crate::sender_online::lookup_domain(addr);
        Some(
            v_flex()
                .gap_2()
                .mt_1()
                .pt_2()
                .border_t_1()
                .border_color(p.border)
                .child(list)
                .child(div().text_xs().text_color(p.muted).child(
                    tr!("Does this look right, for example your own alert system sending from a \
                     server you know? Then mark the sender as verified. Mails with this \
                     address get no warning anymore, also a faked one."),
                ))
                .child(
                    h_flex()
                        .gap_2()
                        // four buttons, a narrow pane puts them under each other
                        .flex_wrap()
                        .child(
                            Button::new("verify-mark")
                                .outline()
                                .icon(IconName::BadgeCheck)
                                .label(tr!("Mark as verified"))
                                .small()
                                .tooltip(tr!("Settings > Privacy & security takes it back"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    // for good and also for a faked mail: ask once more
                                    let mark = mark.clone();
                                    this.ask(
                                        tr!("Mark the sender as verified?"),
                                        tr!(
                                            "Mails from {mark} get no warning anymore, also a faked one. \
                                             Settings > Privacy & security takes it back.", mark = mark),
                                        tr!("Mark as verified"),
                                        true,
                                        move |this, cx| {
                                            this.verify_open = None;
                                            this.verify_sender(&mark, cx)
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("verify-online")
                                .outline()
                                .icon(IconName::ExternalLink)
                                .label(tr!("Check headers…"))
                                .small()
                                .tooltip(tr!("Check the headers online at the Microsoft Message Header Analyzer, it asks first"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.check_headers_online(&headers_of, cx)
                                })),
                        )
                        .children(domain.map(|d| {
                            Button::new("verify-domain")
                                .outline()
                                .icon(IconName::Globe)
                                .label(tr!("Check domain…"))
                                .small()
                                .tooltip(tr!("Check the SPF and DMARC rules of the domain online at MXToolbox, it asks first"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.check_domain_online(&d, cx)
                                }))
                        }))
                        .child(
                            Button::new("verify-close")
                                .outline()
                                .label(tr!("Close"))
                                .small()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_verify(&close, cx)
                                })),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use outlook_core::sender_auth::details;

    #[test]
    fn check_words_are_plain() {
        assert_eq!(plain_check("SPF", "softfail"), "the sending server is probably not allowed for this domain (softfail)");
        assert_eq!(plain_check("DKIM", "pass"), "OK (pass)");
        assert_eq!(plain_check("X", "weird"), "weird");
        assert_eq!(
            plain_reason("spf fail, dmarc fail"),
            "SPF: the sending server is not allowed for this domain (fail); DMARC: the mail does not match the rules of the domain (fail)"
        );
        assert_eq!(plain_reason("spf fail, odd"), "SPF: the sending server is not allowed for this domain (fail); odd");
    }

    #[test]
    fn domains_of_one_org() {
        assert!(same_org("alerts.example.com", "example.com"));
        assert!(same_org("Example.com", "example.com"));
        assert!(!same_org("evilexample.com", "example.com"));
        assert!(!same_org("", "example.com"));
        assert!(!same_org("example.com", "com"));
        assert!(same_org("Mail.Example.com", "example.COM"));
    }

    #[test]
    fn lines_show_what_is_wrong() {
        let info = mail::extras::SenderInfo {
            auth: details("spf=fail smtp.mailfrom=bulk.other.net; dkim=none; dmarc=fail"),
            return_path: Some("b@bulk.other.net".into()),
            reply_to: Some("desk@example.com".into()),
        };
        let l = lines(&info, "alerts@example.com");
        let get = |n: &str| l.iter().find(|x| x.label == n).unwrap();
        assert!(get("Sent by").bad);
        assert!(get("Signed by").bad);
        assert!(!get("Answers go to").bad);
        assert!(get("SPF").bad);
        assert!(!get("From").bad);

        // an internal mail from a own server: nothing red but the missing signature
        let info = mail::extras::SenderInfo {
            auth: details("spf=none smtp.mailfrom=mon.example.com; dkim=none"),
            ..Default::default()
        };
        let l = lines(&info, "alerts@example.com");
        assert_eq!(l.iter().filter(|x| x.bad).count(), 1);
    }
}
