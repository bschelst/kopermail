// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Verify sender" under the unverified warning (issue 5): what the own server checked
//! and where the mail came from, so the user can judge it before he marks the sender
//! as verified.

use gpui::{Context, Div, ParentElement as _, Styled as _, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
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
    let mut out = vec![Line { label: "From", value: shown, bad: false }];
    let mailed = info
        .auth
        .mailed_by
        .clone()
        .or_else(|| info.return_path.as_deref().map(|r| domain_of(r).to_owned()));
    if let Some(m) = mailed {
        let bad = !same_org(&m, from_dom);
        let value = if bad { format!("{m} (not the domain of the From)") } else { m };
        out.push(Line { label: "Sent by", value, bad });
    }
    match &info.auth.signed_by {
        Some(s) => {
            let bad = !same_org(s, from_dom);
            let value = if bad { format!("{s} (not the domain of the From)") } else { s.clone() };
            out.push(Line { label: "Signed by", value, bad });
        }
        None => out.push(Line {
            label: "Signed by",
            value: "nobody, the mail has no valid signature".into(),
            bad: true,
        }),
    }
    if let Some(r) = info.reply_to.as_deref().filter(|r| !r.eq_ignore_ascii_case(from)) {
        let bad = !same_org(domain_of(r), from_dom);
        out.push(Line { label: "Answers go to", value: r.to_owned(), bad });
    }
    for (label, result) in &info.auth.checks {
        out.push(Line { label, value: result.clone(), bad: failed(result) });
    }
    if let Some(by) = &info.auth.checked_by {
        out.push(Line { label: "Checked by", value: by.clone(), bad: false });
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
        Some(
            v_flex()
                .gap_2()
                .mt_1()
                .pt_2()
                .border_t_1()
                .border_color(p.border)
                .child(list)
                .child(div().text_xs().text_color(p.muted).child(
                    "Does this look right, for example your own alert system sending from a \
                     server you know? Then mark the sender as verified. Mails with this \
                     address get no warning anymore, also a faked one.",
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("verify-mark")
                                .outline()
                                .icon(IconName::BadgeCheck)
                                .label("Mark as verified")
                                .small()
                                .tooltip("Settings > Privacy & security takes it back")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.verify_open = None;
                                    this.verify_sender(&mark, cx)
                                })),
                        )
                        .child(
                            Button::new("verify-close")
                                .ghost()
                                .label("Close")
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
