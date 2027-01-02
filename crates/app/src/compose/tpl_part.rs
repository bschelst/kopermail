// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The part of a mail that a template wrote. A default template fills it when the
//! window opens, picking another one in the Templates menu swaps that part, the rest
//! (what was typed around it, the quoted mail) stays.

use gpui::{Context, Window};
use mail::ComposeKind;
use outlook_core::{MessageBody, MessageSummary};
use settings::{Template, TemplateKind};

use super::ComposeView;
use super::format::snippet_html;
use crate::state::Shell;
use crate::tvars::{CURSOR, Ctx, Mode, Priority, ctx::Want, expand};

/// the line on top of the quoted mail, see `quote_html`
pub(crate) const QUOTE_LINE: &str = "________________________________";

/// What the last template (or no template) put in the mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Applied {
    /// its text as the editor has it (blocks with a newline between), "" = nothing known
    pub part: String,
    /// the template had the original mail in it ({{KM_Quotes}} / {{KM_Text}})
    pub holds_quote: bool,
    /// the subject it gave, a next template may change that one
    pub subject: Option<String>,
}

/// A template filled in, ready to go in the mail.
#[derive(Debug, Clone, Default)]
pub(crate) struct Built {
    /// html of the template with the signature under it
    pub html: String,
    pub holds_quote: bool,
    /// the stored signature it came with
    pub signature: Option<String>,
    pub cursor: bool,
    pub priority: Option<Priority>,
    /// None: the template has no subject
    pub subject: Option<String>,
}

pub(crate) fn kind_of(k: &ComposeKind) -> TemplateKind {
    match k {
        ComposeKind::New => TemplateKind::New,
        ComposeKind::Reply(_) | ComposeKind::ReplyAll(_) => TemplateKind::Reply,
        ComposeKind::Forward(_) => TemplateKind::Forward,
    }
}

fn has_var(body: &str, var: &str) -> bool {
    body.to_ascii_lowercase().contains(var)
}

/// The template puts the original mail in itself, then it is not added under it.
pub(crate) fn holds_quote(body: &str) -> bool {
    has_var(body, "{{km_quotes}}") || has_var(body, "{{km_text}}")
}

/// The template has {{KM_Signature}} somewhere (also the one with a name), no second
/// signature under it then.
fn places_signature(body: &str) -> bool {
    let low = body.to_ascii_lowercase();
    let tag = "{{km_signature";
    low.match_indices(tag)
        .any(|(at, _)| matches!(low.as_bytes().get(at + tag.len()), Some(b'}' | b':' | b'=')))
}

/// The template part with the signature: an empty line to type on when there is no
/// template (the start of a mail like always), the signature with an empty line above.
pub(crate) fn part_html(template: Option<&str>, signature: Option<&str>) -> String {
    let mut h = template
        .map(str::to_owned)
        .unwrap_or_else(|| String::from("<div><br></div>"));
    if let Some(sig) = signature {
        h.push_str("<div><br></div>");
        h.push_str(sig);
    }
    h
}

/// The text of some html like the editor holds it, without the cursor mark.
pub(crate) fn flat_of(html: &str) -> String {
    richtext::from_html(&html.replace(CURSOR, "")).flat_text()
}

/// Where the quoted mail starts in the text, the empty line above it counted with it.
pub(crate) fn quote_start(flat: &str) -> Option<usize> {
    let at = flat.find(&format!("\n{QUOTE_LINE}"))?;
    Some(if flat[..at].ends_with('\n') { at - 1 } else { at })
}

/// The bytes of `flat` a new template goes in place of. `sel` is the selection, used
/// when nothing is known of a template before. Typed in the old part itself: all
/// above the quote goes (the quote stays always).
pub(crate) fn part_range(
    flat: &str,
    applied: &Applied,
    new_holds_quote: bool,
    sel: (usize, usize),
) -> (usize, usize) {
    let (a, b) = if applied.part.is_empty() {
        (sel.0.min(sel.1), sel.0.max(sel.1))
    } else {
        match flat.find(&applied.part) {
            Some(a) => (a, a + applied.part.len()),
            None => (0, quote_start(flat).unwrap_or(flat.len())),
        }
    };
    let (a, b) = (a.min(flat.len()), b.min(flat.len()));
    // the new one brings the original itself, the quote under it would be there twice
    let quote_below = quote_start(flat).is_some_and(|q| q >= b);
    if new_holds_quote && !applied.holds_quote && quote_below {
        (a, flat.len())
    } else {
        (a, b)
    }
}

/// Fill a template in. `signature` is the stored signature that goes with it.
pub(crate) fn build(t: &Template, ctx: &mut Ctx, signature: Option<&str>) -> Built {
    let sig_html = signature.map(snippet_html);
    ctx.signature = sig_html.clone().unwrap_or_default();
    let body = expand(&t.body, ctx, Mode::Html);
    let subject = (!t.subject.trim().is_empty()).then(|| {
        let s = expand(&t.subject, ctx, Mode::Plain);
        let line = s.text.replace(CURSOR, "").replace(['\r', '\n'], " ");
        (line.trim().to_owned(), s.priority)
    });
    let sig = if places_signature(&t.body) {
        None
    } else {
        sig_html.as_deref()
    };
    Built {
        html: part_html(Some(&snippet_html(&body.text)), sig),
        holds_quote: holds_quote(&t.body),
        signature: signature.map(str::to_owned),
        cursor: body.cursor,
        priority: body.priority.or(subject.as_ref().and_then(|s| s.1)),
        subject: subject.map(|s| s.0),
    }
}

impl Shell {
    /// The default template of this kind of mail filled in, None when the account has
    /// none (the mail starts like always then).
    pub(super) fn start_template(
        &self,
        kind: &ComposeKind,
        from: &str,
        original: Option<&(MessageSummary, Option<MessageBody>)>,
        subject: &str,
        me: &str,
        cx: &gpui::App,
    ) -> Option<Built> {
        let m = &self.settings.mail;
        let t = m.default_template(from, kind_of(kind))?;
        let sig = m
            .template_signature(t, from)
            .or_else(|| m.default_signature(from, !matches!(kind, ComposeKind::New)))
            .map(|s| s.text.clone());
        let (to, cc) = super::cached_recipients(original, kind, me);
        let clipboard = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .unwrap_or_default();
        let mut ctx = self.tvars_ctx(Want {
            account: from,
            orig_id: original.map(|(o, _)| o.id.as_str()),
            orig_account: from,
            to: &to.join("; "),
            cc: &cc.join("; "),
            subject,
            reply: !matches!(kind, ComposeKind::New),
            clipboard,
            template: &t.body,
        });
        Some(build(t, &mut ctx, sig.as_deref()))
    }
}

impl ComposeView {
    /// The text of the signature a template uses: its own, else the account one.
    fn signature_for(&self, t: Option<&Template>) -> Option<String> {
        t.and_then(|t| t.signature.as_ref())
            .and_then(|n| self.signatures.iter().find(|s| &s.name == n))
            .map(|s| s.text.clone())
            .or_else(|| self.default_sig.clone())
    }

    /// A template (or none) in place of the part the last one wrote. Its variables are
    /// filled in, the subject changes when it is still the one we gave it.
    pub(super) fn use_template(
        &mut self,
        t: Option<Template>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sig = self.signature_for(t.as_ref());
        let built = match &t {
            Some(t) => {
                let mut ctx = self.vars_ctx(&t.body, cx);
                build(t, &mut ctx, sig.as_deref())
            }
            // like a fresh mail: the empty line on top, cursor there
            None => Built {
                html: part_html(
                    Some(&format!("<div>{CURSOR}</div>")),
                    sig.as_deref().map(snippet_html).as_deref(),
                ),
                cursor: true,
                signature: sig.clone(),
                ..Built::default()
            },
        };
        let subject_now = self.subject.read(cx).value().trim().to_owned();
        let ours = subject_now.is_empty() || self.applied.subject.as_deref() == Some(&subject_now);
        let mut new_subject = self.applied.subject.clone();
        if let (true, Some(s)) = (ours, built.subject.clone()) {
            self.subject
                .update(cx, |i, cx| i.set_value(s.clone(), window, cx));
            new_subject = Some(s);
        }
        if let Some(p) = built.priority {
            self.take_priority(Some(p));
        }
        // the old one had the original in it, the new one not: the quote comes back
        let mut html = built.html.clone();
        if !built.holds_quote
            && self.applied.holds_quote
            && let Some(q) = &self.quote_html
        {
            html.push_str(q);
        }
        let doc = richtext::from_html(&html);
        let applied = self.applied.clone();
        self.editor.update(cx, |e, cx| {
            let (flat, sel, pos) = {
                let d = e.doc();
                let (s1, s2) = e.selection();
                let flat = d.flat_text();
                let sel = (d.to_flat(s1), d.to_flat(s2));
                let (a, b) = part_range(&flat, &applied, built.holds_quote, sel);
                (flat, (a, b), (d.from_flat(a), d.from_flat(b)))
            };
            let was = flat.get(sel.0..sel.1).unwrap_or_default();
            if !e.replace_range_doc(pos.0, pos.1, was, &doc, cx) {
                e.insert_doc(&doc, cx);
            }
            if built.cursor {
                e.take_marker(CURSOR, cx);
            }
        });
        self.sigs_put = Some(built.signature.clone().into_iter().collect());
        self.applied = Applied {
            part: flat_of(&built.html),
            holds_quote: built.holds_quote,
            subject: new_subject,
        };
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(part: &str) -> Applied {
        Applied {
            part: part.into(),
            ..Applied::default()
        }
    }

    const QUOTE: &str = "\n________________________________\nFrom: Ann\n\nHi there";

    #[test]
    fn swaps_only_the_old_part() {
        let flat = format!("Typed first\nHello Ann,\nThanks\n\nBart{QUOTE}");
        let (a, b) = part_range(&flat, &applied("Hello Ann,\nThanks\n\nBart"), false, (0, 0));
        assert_eq!(&flat[a..b], "Hello Ann,\nThanks\n\nBart");
        // what is around it stays
        let out = format!("{}NEW{}", &flat[..a], &flat[b..]);
        assert_eq!(out, format!("Typed first\nNEW{QUOTE}"));
    }

    #[test]
    fn typed_inside_it_takes_all_above_the_quote() {
        let flat = format!("Hello Ann, changed\n{QUOTE}");
        let (a, b) = part_range(&flat, &applied("Hello Ann,\nThanks"), false, (3, 3));
        assert_eq!(a, 0);
        // the empty line above the quote and the quote stay
        assert!(flat[b..].starts_with(&format!("\n{QUOTE_LINE}")) || flat[b..].starts_with('\n'));
        assert!(flat[b..].contains("Hi there"));
        assert_eq!(&flat[a..b], "Hello Ann, changed");
        // a new mail without a quote: all of it
        let (a, b) = part_range("abc", &applied("zzz"), false, (0, 0));
        assert_eq!((a, b), (0, 3));
    }

    #[test]
    fn nothing_known_goes_at_the_cursor() {
        let flat = "one two";
        assert_eq!(part_range(flat, &Applied::default(), false, (4, 3)), (3, 4));
        // a selection past the end is cut off
        assert_eq!(part_range(flat, &Applied::default(), false, (99, 99)), (7, 7));
    }

    #[test]
    fn a_template_with_the_quote_takes_the_quote_below() {
        let flat = format!("\n\nBart{QUOTE}");
        let (a, b) = part_range(&flat, &applied("\n\nBart"), true, (0, 0));
        assert_eq!((a, b), (0, flat.len()));
        // the old one had it already: only its own part
        let old = Applied {
            part: "Hi\n> quoted".into(),
            holds_quote: true,
            subject: None,
        };
        assert_eq!(part_range("Hi\n> quoted\nme", &old, true, (0, 0)), (0, 11));
    }

    #[test]
    fn the_part_is_found_in_the_whole_mail() {
        let part = part_html(
            Some("<div>Hello <b>Ann</b>,</div><div>\u{E000}</div>"),
            Some("<div>Bart</div><div>Kopermail</div>"),
        );
        let quote = format!(
            "<div><br></div><div>{QUOTE_LINE}</div><div><b>From:</b> Ann</div>\
             <div><br></div><div>Hi there</div>"
        );
        let whole = flat_of(&format!("{part}{quote}"));
        let p = flat_of(&part);
        assert!(!p.is_empty());
        assert!(!p.contains(CURSOR));
        let at = whole.find(&p).expect("part in the mail");
        assert_eq!(at, 0);
        let q = quote_start(&whole).expect("quote");
        assert!(q >= p.len());
    }

    #[test]
    fn variables_that_change_how_it_goes_in() {
        assert!(holds_quote("<div>{{KM_Quotes}}</div>"));
        assert!(holds_quote("{{km_text}}"));
        assert!(!holds_quote("{{KM_Quotes=\"x\"}}"));
        assert!(places_signature("a {{KM_Signature}}"));
        assert!(places_signature("a {{KM_Signature:\"Work\"}}"));
        assert!(places_signature("a {{km_signature=&quot;Work&quot;}}"));
        assert!(!places_signature("a {{KM_SignatureX}}"));
        assert_eq!(kind_of(&ComposeKind::ReplyAll("x".into())), TemplateKind::Reply);
        assert_eq!(kind_of(&ComposeKind::Forward("x".into())), TemplateKind::Forward);
        assert_eq!(part_html(None, None), "<div><br></div>");
    }
}
