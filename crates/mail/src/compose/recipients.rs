// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Addresses: read them, and who gets a reply.

use super::*;

/// "Ann <ann@x.com>" or "ann@x.com" to the bare address, None when it is no address.
/// The name of "Name <address>", without quotes, empty for a bare address.
pub fn display_name(raw: &str) -> String {
    let raw = raw.trim();
    match raw.rfind('<') {
        Some(i) if raw.ends_with('>') => raw[..i].trim().trim_matches('"').trim().to_owned(),
        _ => String::new(),
    }
}

pub fn bare_address(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let addr = match (raw.rfind('<'), raw.ends_with('>')) {
        (Some(start), true) => &raw[start + 1..raw.len() - 1],
        _ => raw,
    }
    .trim();
    let (local, domain) = addr.split_once('@')?;
    let ok = !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && addr.len() <= MAX_ADDRESS
        && !addr
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';'));
    ok.then_some(addr)
}

/// What the user typed in a To/Cc/Bcc field. A ; always splits. A , only splits after
/// an address: exchange names are often "Last, First <a@b.com>", and that comma is
/// part of the name. Nothing splits inside "quotes" or <brackets>.
pub fn split_addresses(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut angle) = (false, false);
    let mut push = |cur: &mut String| {
        // loose commas around an entry ("a@x.com, ,") are typing leftovers
        let t = cur.trim_matches(|c: char| c == ',' || c.is_whitespace());
        if !t.is_empty() {
            out.push(t.to_owned());
        }
        cur.clear();
    };
    for c in input.chars() {
        match c {
            '"' if !angle => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            ';' if !quoted && !angle => {
                push(&mut cur);
                continue;
            }
            ',' if !quoted && !angle && cur.contains('@') => {
                push(&mut cur);
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    push(&mut cur);
    out
}

fn same_person(a: &str, b: &str) -> bool {
    let bare = |r: &str| bare_address(r).unwrap_or(r).trim().to_ascii_lowercase();
    bare(a) == bare(b)
}

fn is_off(r: &str, off: &[String]) -> bool {
    off.iter().any(|o| same_person(r, o))
}

/// To and Cc as they go out.
pub(super) fn final_recipients(d: &Draft, r: &DraftRef) -> (Vec<String>, Vec<String>) {
    if d.exact_recipients {
        (merged(&[], &d.to), merged(&[], &d.cc))
    } else {
        let kept = |list: &[String]| -> Vec<String> {
            // who was moved to bcc may not come back where all can see it
            let bcc = |r: &String| d.bcc.iter().any(|b| same_person(r, b));
            list.iter().filter(|r| !is_off(r, &d.recipients_off) && !bcc(r)).cloned().collect()
        };
        (merged(&kept(&r.server_to), &d.to), merged(&kept(&r.server_cc), &d.cc))
    }
}

/// Who a reply goes to, like outlook does it: the reply-to of the mail or else the
/// sender. Reply all adds the other To and Cc, never the user self.
pub async fn reply_recipients(
    api: &impl MailApi,
    id: &str,
    all: bool,
    me: &str,
) -> Result<(Vec<String>, Vec<String>)> {
    let path = format!(
        "{}?$select=From,Sender,ToRecipients,CcRecipients,ReplyTo",
        message_path(id)
    );
    let v = api
        .request(FetchRequest::get(path))
        .await?
        .context("the mail came back empty")?;
    Ok(pick_reply_recipients(&v, all, me))
}

pub(super) fn pick_reply_recipients(v: &Value, all: bool, me: &str) -> (Vec<String>, Vec<String>) {
    let single = |key: &str| {
        field(v, key)
            .map(|one| recipients(&json!({ "L": [one] }), "L"))
            .unwrap_or_default()
    };
    let mut first = recipients(v, "ReplyTo");
    if first.is_empty() {
        first = single("From");
    }
    if first.is_empty() {
        first = single("Sender");
    }
    let me = me.trim().to_ascii_lowercase();
    let not_me =
        |r: &String| me.is_empty() || bare_address(r).is_none_or(|a| a.to_ascii_lowercase() != me);
    if !all {
        return (first, Vec::new());
    }
    let to: Vec<String> = merged(&first, &recipients(v, "ToRecipients"))
        .into_iter()
        .filter(not_me)
        .collect();
    let key = |r: &String| bare_address(r).unwrap_or(r).to_ascii_lowercase();
    let in_to: std::collections::HashSet<String> = to.iter().map(key).collect();
    let cc = merged(&[], &recipients(v, "CcRecipients"))
        .into_iter()
        .filter(not_me)
        .filter(|r| !in_to.contains(&key(r)))
        .collect();
    // a mail to yourself: reply all keeps you rather than nobody
    let to = if to.is_empty() { first } else { to };
    (to, cc)
}

/// Server recipients first, then ours, every address once.
fn merged(server: &[String], ours: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    server
        .iter()
        .chain(ours)
        .filter(|r| {
            let key = bare_address(r).unwrap_or(r).to_ascii_lowercase();
            seen.insert(key)
        })
        .cloned()
        .collect()
}

pub(super) fn recipient_list(list: &[String], field: &str) -> Result<Vec<Value>> {
    if list.len() > MAX_RECIPIENTS {
        bail!("too many {field} recipients");
    }
    list.iter()
        .map(|raw| {
            let addr = bare_address(raw)
                .with_context(|| format!("not a mail address in {field}: {raw}"))?;
            Ok(json!({ "EmailAddress": { "Address": addr } }))
        })
        .collect()
}
