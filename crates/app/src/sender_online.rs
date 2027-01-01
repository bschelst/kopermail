// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Check online" under Verify sender: a second opinion from a outside service. Nothing
//! goes out before the user said yes to a question that tells what goes where.
//! The headers go trough the clipboard (the analyzer has no way to take them in the
//! link), for the domain check only the domain name is in the link.

use lang::tr;
use gpui::{ClipboardItem, Context};

use crate::state::Shell;

/// Microsofts message header analyzer, the address its project page gives
const HEADER_ANALYZER: &str = "https://mha.azurewebsites.net/pages/mha.html";

/// The headers are never this big, a cut keeps a odd mail from filling the clipboard
const MAX_HEADERS: usize = 256 * 1024;

/// The header part of a mail: everything before the first empty line.
pub(crate) fn header_part(mime: &str) -> &str {
    let end = [mime.find("\r\n\r\n"), mime.find("\n\n")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(mime.len());
    let head = &mime[..end];
    if head.len() <= MAX_HEADERS {
        return head;
    }
    // on a char border, a cut in the middle of a utf-8 char panics
    let mut cut = MAX_HEADERS;
    while !head.is_char_boundary(cut) {
        cut -= 1;
    }
    &head[..cut]
}

/// The domain of the sender when it is a plain domain name, else None: a odd From
/// may not make a link that does something else.
pub(crate) fn lookup_domain(addr: &str) -> Option<String> {
    let domain = addr.trim().rsplit_once('@')?.1.trim_end_matches('.').to_ascii_lowercase();
    let plain = domain.len() <= 253
        && domain.contains('.')
        && domain
            .split('.')
            .all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-'))
        && domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        // a ip address is no domain with dmarc rules
        && !domain.rsplit('.').next().is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit()));
    plain.then_some(domain)
}

/// The MXToolbox page that looks up the dmarc rules of the domain right away.
pub(crate) fn domain_check_url(domain: &str) -> String {
    format!("https://mxtoolbox.com/SuperTool.aspx?action=dmarc%3a{domain}&run=toolpage")
}

impl Shell {
    /// Ask first, then copy the headers and open the analyzer in the browser.
    pub(crate) fn check_headers_online(&mut self, mail: &str, cx: &mut Context<Self>) {
        let mail = mail.to_owned();
        let generation = self.account_gen;
        self.ask(
            tr!("Send the headers to Microsoft?"),
            tr!("Kopermail copies the headers of this mail to the clipboard and opens the \
             Microsoft Message Header Analyzer in your browser. Paste them there and press \
             Analyze headers. The headers hold your own address, the servers the mail \
             passed and their IP addresses, not the text of the mail."),
            tr!("Copy and open"),
            false,
            move |this, cx| {
                // an other account opened while the question was up: its session does
                // not know this mail
                if this.account_gen == generation {
                    this.copy_headers_and_open(mail, cx);
                }
            },
            cx,
        );
    }

    fn copy_headers_and_open(&mut self, mail: String, cx: &mut Context<Self>) {
        self.server(
            tr!("Copying the headers"),
            move |h| async move {
                // just the headers first, the whole mail only when the server gave none
                // a server that does not know the $select gives an error, also then the whole mail
                match mail::folders::headers(&h, &mail).await {
                    Ok(head) if !head.trim().is_empty() => return Ok(head),
                    Ok(_) => {}
                    Err(e) => tracing::debug!("only headers failed, whole mail now: {e:#}"),
                }
                let mime = mail::folders::mime(&h, &mail).await?;
                anyhow::Ok(header_part(&mime).to_owned())
            },
            |this, head: String, cx| {
                let head = header_part(&head);
                if head.trim().is_empty() {
                    this.notice = Some(tr!("This mail has no headers to check").into());
                    cx.notify();
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(head.to_owned()));
                this.notice = Some(tr!("Headers copied, paste them in the analyzer").into());
                this.open_link(HEADER_ANALYZER, cx);
            },
            cx,
        );
    }

    /// Ask first, then look the domain up at MXToolbox. Only the domain goes out.
    pub(crate) fn check_domain_online(&mut self, domain: &str, cx: &mut Context<Self>) {
        let url = domain_check_url(domain);
        self.ask(
            tr!("Look up the domain at MXToolbox?"),
            tr!(
                "Your browser opens MXToolbox with {domain} in the link. It shows the SPF and \
                 DMARC rules of that domain. Only the domain name goes there, nothing of the \
                 mail. It says how the domain is set up, not if this mail is real.", domain = domain),
            tr!("Open MXToolbox"),
            false,
            move |this, cx| this.open_link(&url, cx),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_stop_at_the_first_empty_line() {
        let mime = "From: a@b.c\r\nSubject: hi\r\n\r\nbody\r\n\r\nmore";
        assert_eq!(header_part(mime), "From: a@b.c\r\nSubject: hi");
        assert_eq!(header_part("From: a\n\nbody"), "From: a");
        assert_eq!(header_part("only headers"), "only headers");
    }

    #[test]
    fn huge_headers_are_cut_on_a_char() {
        let mime = "é".repeat(MAX_HEADERS);
        let head = header_part(&mime);
        assert!(head.len() <= MAX_HEADERS);
        assert!(head.chars().all(|c| c == 'é'));
    }

    #[test]
    fn only_a_plain_domain_makes_a_link() {
        assert_eq!(lookup_domain("Alert@Mail.Example.com").as_deref(), Some("mail.example.com"));
        assert_eq!(lookup_domain("a@example.com.").as_deref(), Some("example.com"));
        assert_eq!(lookup_domain("no-at-sign"), None);
        assert_eq!(lookup_domain("a@localhost"), None);
        assert_eq!(lookup_domain("a@exa mple.com"), None);
        assert_eq!(lookup_domain("a@example.com&run=x"), None);
        assert_eq!(lookup_domain("a@-bad.com"), None);
        assert_eq!(lookup_domain("a@bad..com"), None);
        assert_eq!(lookup_domain("a@1.2.3.4"), None);
        assert_eq!(lookup_domain("a@host.1example.com").as_deref(), Some("host.1example.com"));
    }

    #[test]
    fn the_domain_link_asks_dmarc() {
        assert_eq!(
            domain_check_url("example.com"),
            "https://mxtoolbox.com/SuperTool.aspx?action=dmarc%3aexample.com&run=toolpage"
        );
    }
}
