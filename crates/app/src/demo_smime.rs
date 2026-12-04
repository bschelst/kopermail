// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! --demo-open=smime-settings | compose-smime | smime-mail: S/MIME with made up
//! certificates (a demo CA that no system trusts), nothing goes in the keyring.

use gpui::Context;

use crate::state::Shell;

pub(crate) const MODES: &[&str] = &["smime-settings", "compose-smime", "smime-mail"];

const YEAR: u64 = 365 * 24 * 3600;

fn now() -> u64 {
    u64::try_from(crate::smime_store::now_secs()).unwrap_or(0)
}

pub(crate) fn setup(s: &mut Shell, open: &str, cx: &mut Context<Shell>) {
    if let Err(e) = try_setup(s, open, cx) {
        tracing::warn!("demo smime: {e:#}");
    }
}

fn try_setup(s: &mut Shell, open: &str, cx: &mut Context<Shell>) -> anyhow::Result<()> {
    use smimemail::demo::{ca, person};
    if s.account.is_none() {
        s.account = Some(("Alex Morgan".into(), "you@example.com".into()));
    }
    let (my_name, my_addr) = s.account.clone().unwrap_or_default();
    let t = now();
    let ca = ca()?;
    let me = person(&ca, &my_name, &my_addr, 100, t - YEAR, t + 2 * YEAR)?;
    let my_cert = me.cert.clone();
    let account = s.active_id.clone();
    s.smime_keep_identity(&account, me, cx);
    let people = [
        ("Ann Lee", "ann@example.com", t + YEAR),
        ("Bob Stone", "bob@example.com", t - 30 * 24 * 3600),
        ("Dana Kim", "dana@example.com", t + 3 * YEAR),
        ("Eli Ward", "eli@example.com", t + YEAR / 2),
        ("Fay Rossi", "fay@example.com", t + YEAR),
        ("Gus Brandt", "gus@example.com", t + 2 * YEAR),
    ];
    for (i, (name, addr, end)) in people.iter().enumerate() {
        let p = person(&ca, name, addr, 200 + i as u32, t - 2 * YEAR, *end)?;
        // the first ones imported, the rest as if learned from their signed mail
        let learned = i >= 2;
        if let Err(e) = s.smime_add_contact_cert(&p.cert, None, learned && *end > t, cx) {
            tracing::warn!("demo smime contact: {e}");
        }
    }
    match open {
        "compose-smime" => {
            let a = account.clone();
            s.update_settings(
                move |st| {
                    st.smime.set_signs(&a, true);
                    st.smime.set_encrypts(&a, true);
                },
                cx,
            );
            let draft = mail::Draft {
                to: vec!["Ann Lee <ann@example.com>".into(), "Bob Stone <bob@example.com>".into()],
                cc: vec!["carol@example.com".into()],
                subject: "Contract draft".into(),
                body: "<div>Hi all,</div><div><br></div><div>The contract is attached, encrypted.</div>".into(),
                html: true,
                smime: Some(mail::SmimeMode { sign: true, encrypt: true }),
                ..mail::Draft::default()
            };
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
        }
        "smime-mail" => {
            let Some(m) = s.visible_messages().first().cloned() else {
                return Ok(());
            };
            s.open_message(m.id.clone(), cx);
            // the sender of the first demo mail signs and encrypts to me
            let from = if m.from_address.contains('@') { m.from_address.clone() } else { "ann@example.com".into() };
            let sender = person(&ca, &m.from, &from, 300, t - YEAR, t + YEAR)?;
            let raw = format!(
                "From: {} <{from}>\r\nTo: {my_addr}\r\nSubject: {}\r\nMIME-Version: 1.0\r\n\
                 Content-Type: text/html; charset=utf-8\r\n\r\n<div>Hi,</div><div><br></div>\
                 <div>Here are the numbers for the quarter, only for you.</div><div><br></div>\
                 <div>Revenue 1.2M, costs 0.8M.</div>\r\n",
                m.from, m.subject
            );
            let mail = smimemail::protect(raw.as_bytes(), smimemail::Protect::SignEncrypt, &sender, &[my_cert])?;
            s.smime_show(&m.id, &mail, cx);
        }
        _ => {}
    }
    cx.notify();
    Ok(())
}
