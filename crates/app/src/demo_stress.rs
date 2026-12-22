// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! --demo-open=stress-<name>[-light|-dark][-reply|-replyall|-forward|-window]: heavy
//! made-up mails to check the reader, the mail window and the compose with. All
//! people and addresses are made up (example.com).

use base64::Engine as _;
use gpui::Context;
use outlook_core::{MessageBody, MessageSummary};

use crate::state::Shell;

/// the stress mails, newest first in the list
const NAMES: &[&str] = &[
    "sender", "smime", "newsletter", "long", "big", "wide", "people", "subject", "plain", "invite",
];

const FIRST: &[&str] = &[
    "Margaretha", "Johannes", "Ana Lucia", "Hiroshi", "Thandiwe", "Wolfgang", "Sofia", "Ciaran",
    "Benedicte", "Agnieszka", "Pieter-Jan", "Theodore", "Annelies", "Lena", "Charlotte",
];
const LAST: &[&str] = &[
    "Vandenberghe", "Oosterhuis", "Castellanos Rivera", "Nakamura", "Mbeki", "Gruber",
    "Lindqvist", "O'Sullivan", "Fontaine", "Kowalczyk", "Verhoeven", "Abernathy-Wilson",
    "Van Kerckhoven", "De Wachter", "Desmet",
];
const DEPT: &[&str] = &["Logistics", "Customs Desk", "Finance", "Warehouse 3", "Planning"];

/// One made-up person, in a few styles: "Last, First (Dept)", plain, a raw address.
fn person(i: usize) -> String {
    let f = FIRST[i % FIRST.len()];
    let l = LAST[(i / FIRST.len() + i) % LAST.len()];
    let addr = format!(
        "{}.{}{i}@example.com",
        f.to_lowercase().replace(' ', ""),
        l.to_lowercase().replace([' ', '\''], "")
    );
    match i % 7 {
        0 => addr,
        1 | 4 => format!("{l}, {f} ({}) <{addr}>", DEPT[i % DEPT.len()]),
        2 => format!("{f} {l} <{addr}>"),
        3 => format!("{l}, {f} Maria-Josephine Alexandra, {} Antwerp-Bruges <{addr}>", DEPT[i % DEPT.len()]),
        _ => format!("{f} {l} <{addr}>"),
    }
}

/// A png as a data url, drawn by `f` per pixel.
fn png_url(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> String {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb(f(x, y)));
    let mut png = Vec::new();
    // writing a png to memory does not fail
    let _ = img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    )
}

fn newsletter() -> String {
    let hero = png_url(560, 180, |x, y| [(30 + x / 6) as u8, (80 + y / 3) as u8, 160]);
    let thumb = png_url(120, 90, |x, y| [200, (x * 2) as u8, (y * 2) as u8]);
    let mut cards = String::new();
    for i in 0..6 {
        cards.push_str(&format!(
            "<tr><td width='130' style='padding:12px'><img src='{thumb}' width='120' height='90' \
             style='display:block;border-radius:6px'></td><td style='padding:12px;font-family:Merriweather,Georgia,serif'>\
             <h3 style='margin:0 0 6px;font-size:18px'>Story {n}: cranes, cargo and calm seas</h3>\
             <p style='margin:0;color:#555;line-height:1.5'>A short made-up teaser text for story {n}, \
             long enough to wrap over two or three lines in a narrow reading pane.</p>\
             <table cellpadding='0' cellspacing='0'><tr><td style='padding-top:10px'>\
             <a href='https://news.example/story/{n}' style='display:inline-block;background:#e3008c;\
             color:#fff;padding:8px 16px;border-radius:20px;text-decoration:none;font-weight:bold'>Read more</a>\
             </td></tr></table></td></tr>",
            n = i + 1
        ));
    }
    format!(
        "<html><head><style>\
         @font-face{{font-family:Merriweather;src:url(https://fonts.example/merriweather.woff2)}}\
         body{{margin:0;background:#eef1f5}} .wrap{{max-width:640px;margin:0 auto}}\
         .foot a{{color:#9ab}} @media (max-width:600px){{.col{{display:block!important;width:100%!important}}}}\
         </style></head><body><table class='wrap' width='100%' cellpadding='0' cellspacing='0' \
         style='max-width:640px;margin:0 auto;background:#fff'>\
         <tr><td style='background:#111827;padding:28px 32px;color:#fff'>\
         <table width='100%'><tr><td style='font-size:28px;font-weight:800;letter-spacing:1px'>HARBOUR WEEKLY</td>\
         <td align='right' style='color:#9ca3af;font-size:13px'>Issue 48 &middot; made-up news</td></tr></table></td></tr>\
         <tr><td><img src='{hero}' width='640' style='display:block;width:100%;height:auto' alt='hero'></td></tr>\
         <tr><td style='padding:24px 32px'><table width='100%' cellpadding='0' cellspacing='0'><tr>\
         <td class='col' width='50%' valign='top' style='padding-right:12px'><h2 style='margin:0'>This week</h2>\
         <p>Two columns side by side, they stack on a phone.</p></td>\
         <td class='col' width='50%' valign='top' style='padding-left:12px;background:#fef3c7'>\
         <p style='padding:12px;margin:0'><b>Note:</b> the quay is closed on Sunday.</p></td></tr></table></td></tr>\
         <tr><td><table width='100%' cellpadding='0' cellspacing='0'>{cards}</table></td></tr>\
         <tr><td align='center' style='padding:28px'><a href='https://news.example/all' \
         style='background:#0f6cbd;color:#fff;padding:14px 32px;font-size:18px;text-decoration:none;\
         border-radius:4px;display:inline-block'>See all stories</a></td></tr>\
         <tr><td class='foot' style='background:#1f2937;color:#9ca3af;padding:20px 32px;font-size:12px'>\
         You get this made-up mail because of the demo. <a href='https://news.example/unsub'>Unsubscribe</a></td></tr>\
         </table></body></html>"
    )
}

/// About 3000 lines of text and a thread of 20 quoted answers under it.
fn long_mail() -> String {
    let mut out = String::with_capacity(400_000);
    out.push_str("<div style='font-family:Calibri,Arial,sans-serif;font-size:11pt'>");
    for i in 1..=3000 {
        out.push_str(&format!(
            "<div>Line {i}: the crane schedule for berth {} moves by {} minutes, see the plan.</div>",
            i % 40,
            i % 55
        ));
    }
    for r in 0..20 {
        let who = person(r + 3);
        out.push_str(&format!(
            "<div style='border-top:1px solid #e1e1e1;padding-top:6px;margin-top:12px'>\
             <b>From:</b> {}<br><b>Sent:</b> Monday {} November 2026 {:02}:15<br>\
             <b>To:</b> Harbour team &lt;team@example.com&gt;<br><b>Subject:</b> RE: crane schedule</div>\
             <div>Answer {} in the thread. Agreed, but berth {} needs one more crane on the night shift.</div>\
             <blockquote style='border-left:2px solid #999;margin:4px 0 4px 8px;padding-left:8px;color:#555'>\
             &gt; quoted line of the answer before, short and plain.</blockquote>",
            who.replace('<', "&lt;").replace('>', "&gt;"),
            (r % 28) + 1,
            (r % 24),
            r + 1,
            r % 9
        ));
    }
    out.push_str("</div>");
    out
}

/// A body of about 5 MB: a long table of shipments.
fn big_mail() -> String {
    let mut out = String::with_capacity(5_300_000);
    out.push_str("<div><p>The full manifest is below, 5 MB of rows.</p><table border='1' cellpadding='3' style='border-collapse:collapse;font-size:12px'>");
    let mut i = 0usize;
    while out.len() < 5_000_000 {
        out.push_str(&format!(
            "<tr><td>{i}</td><td>CONT{:07}</td><td>{}</td><td>Pallets of made-up goods, lot {}</td>\
             <td style='text-align:right'>{} kg</td><td>Berth {}</td></tr>",
            i * 7,
            LAST[i % LAST.len()],
            i % 997,
            (i * 37) % 24_000,
            i % 40
        ));
        i += 1;
    }
    out.push_str("</table></div>");
    out
}

fn wide_mail() -> String {
    let wide = png_url(2200, 120, |x, y| [(x / 9) as u8, 120, (y * 2) as u8]);
    let mut cols = String::new();
    for c in 0..16 {
        cols.push_str(&format!("<td width='150' style='border:1px solid #999;padding:4px'>Column {c} value</td>"));
    }
    format!(
        "<div><p>A table of 2400 px, a long link and a wide picture.</p>\
         <table width='2400' style='width:2400px;border-collapse:collapse'><tr>{cols}</tr><tr>{cols}</tr></table>\
         <p>https://tracking.example.com/shipments/2026/11/30/container/CONT0001234/history?from=antwerp&amp;to=rotterdam&amp;session=abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz0123456789&amp;view=full</p>\
         <p><img src='{wide}' width='2200' height='120' alt='wide'></p><p>End of the wide mail.</p></div>"
    )
}

fn plain_mail() -> String {
    let mut t = String::from("Hello,\n\nThe numbers as a table:\n\n");
    t.push_str("+--------+------------------+----------+\n| Berth  | Ship             |  Tonnes  |\n+--------+------------------+----------+\n");
    for i in 0..12 {
        t.push_str(&format!("| {:<6} | {:<16} | {:>8} |\n", i + 1, LAST[i % LAST.len()], i * 1234));
    }
    t.push_str("+--------+------------------+----------+\n\nWith tabs:\nName\tBerth\tTime\tNote\n");
    for (i, f) in FIRST.iter().take(6).enumerate() {
        t.push_str(&format!("{f}\t{}\t{:02}:00\tok\n", i + 3, 6 + i));
    }
    t.push('\n');
    for _ in 0..3 {
        t.push_str(&"This is one very long line without any break in it, it goes on and on about cranes and berths and schedules ".repeat(6));
        t.push('\n');
    }
    t.push_str(&format!("{}\n\nKind regards\n", "x".repeat(600)));
    t
}

fn long_subject() -> String {
    let piece = "Container shipment 4711 🚢📦 harbour planning שלום עולם, the berth list مرحبا بالعالم and customs ✅ ";
    piece.repeat(6).chars().take(400).collect()
}

const LONG_SENDER: &str = "Vandenberghe-Oosterhuis, Margaretha Johanna Frederika (Logistics and Customs Coordination, Harbour Operations Antwerp-Bruges)";

fn attachments() -> Vec<mail::attachments::AttachmentInfo> {
    let names = [
        "Quarterly_Harbour_Logistics_Report_Final_v12_reviewed_by_finance_and_customs_department_2026-11-30_signed.pdf",
        "manifest.xlsx",
        "berth plan.docx",
        "photo_0001.jpg",
        "Container inspection pictures from the night shift at berth 17 with the damaged seal and the broken lock.zip",
        "notes.txt",
        "a.pdf",
        "Customs declaration form EX-A for shipment CONT0001234 and CONT0001235 and CONT0001236.pdf",
        "schedule-week-49.ics",
        "crane_maintenance_log_2026_full_year_including_the_unplanned_stops_and_the_reasons_given.csv",
        "invoice 2026-118.pdf",
        "map.png",
        "contract_v3_FINAL_final_really_final.docx",
        "readme.md",
        "presentation for the board meeting about the new terminal and the dredging works.pptx",
    ];
    names
        .iter()
        .enumerate()
        .map(|(i, n)| mail::attachments::AttachmentInfo {
            id: format!("stress-att-{i}"),
            name: (*n).into(),
            content_type: "application/octet-stream".into(),
            size: 4_000 + (i as u64 * 731_113) % 9_000_000,
            inline: false,
            is_item: false,
            content_id: None,
            link: None,
        })
        .collect()
}

/// The list row and the body of one stress mail.
fn mail_of(name: &str, now: i64, rank: i64) -> (MessageSummary, MessageBody) {
    let id = format!("stress-{name}");
    let me = "Alex Morgan <you@example.com>".to_owned();
    let (mut from, mut subject) = ("Harbour Weekly".to_owned(), format!("Stress: {name}"));
    let (mut to, mut cc) = (vec![me.clone()], Vec::new());
    let (mut html, mut text) = (None, String::new());
    match name {
        "newsletter" => html = Some(newsletter()),
        "long" => html = Some(long_mail()),
        "big" => html = Some(big_mail()),
        "wide" => html = Some(wide_mail()),
        "people" => {
            to = (0..100).map(person).collect();
            cc = (100..200).map(person).collect();
            html = Some("<div>Hi all,</div><div><br></div><div>Please read the plan before Thursday.</div>".into());
        }
        "subject" => {
            subject = long_subject();
            from = LONG_SENDER.into();
            html = Some("<div>A short body under a very long subject.</div>".into());
        }
        "plain" => text = plain_mail(),
        // a long name and address at a made-up domain, the sender check failed
        "sender" => {
            from = "IT Communications Department, Corporate Security and Compliance Office".into();
            subject = "Action required: confirm your mailbox before Friday".into();
            html = Some("<div>Please confirm your mailbox with the link below.</div>".into());
        }
        "invite" => {
            subject = "Invitation: crane planning for the winter season".into();
            html = Some("<div>Please join, the agenda follows.</div>".into());
        }
        _ => text = "Signed mail".into(),
    }
    if text.is_empty() {
        text = html.as_deref().map(mail::format::html_to_text).unwrap_or_default();
    }
    let addr = if name == "sender" {
        "it.communications.department@verylongsubsidiary-example.com".to_owned()
    } else {
        format!("{}@example.com", name)
    };
    let summary = MessageSummary {
        id: id.clone(),
        folder_id: "inbox".into(),
        subject,
        from: from.clone(),
        // like a server preview: one line, no table lines of the text version
        preview: text
            .chars()
            // a table line between two cells is a space, else the cells run together
            .map(|c| if ('\u{2500}'..='\u{257F}').contains(&c) { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(160)
            .collect(),
        received: now - rank * 60,
        is_read: rank > 0,
        has_attachments: name == "big",
        from_address: addr.clone(),
        conversation_id: id.clone(),
        to: to.first().cloned().unwrap_or_default(),
        invite: name == "invite",
        size: html.as_ref().map_or(text.len(), String::len) as u64,
        focused: true,
        ..MessageSummary::default()
    };
    let body = MessageBody {
        id,
        to,
        cc,
        from: format!("{from} <{addr}>"),
        text,
        html,
        ..MessageBody::default()
    };
    (summary, body)
}

fn invite_event(now: i64) -> mail::calendar::Event {
    use mail::calendar::{Attendee, Event, Response};
    Event {
        id: "stress-invite-ev".into(),
        subject: "Crane planning for the winter season".into(),
        start: now + 2 * 24 * 3600,
        end: now + 2 * 24 * 3600 + 5400,
        location: "Harbour house, room 4.12 (third floor, ask at the desk)".into(),
        organizer: "Harbour Weekly".into(),
        organizer_address: "invite@example.com".into(),
        response: Response::NotResponded,
        response_requested: true,
        attendees: (0..30)
            .map(|i| Attendee { name: person(i + 1), address: format!("p{i}@example.com"), ..Attendee::default() })
            .collect(),
        ..Event::default()
    }
}

/// Puts the stress mails in the demo inbox, true when `open` was one of ours.
pub(crate) fn run(s: &mut Shell, open: &str, cx: &mut Context<Shell>) -> bool {
    let Some(rest) = open.strip_prefix("stress-") else {
        return false;
    };
    let mut parts: Vec<&str> = rest.split('-').collect();
    let Some(&name) = parts.first() else {
        return false;
    };
    if !NAMES.contains(&name) {
        return false;
    }
    parts.remove(0);
    let now = chrono::Utc::now().timestamp();
    let t = std::time::Instant::now();
    let mails: Vec<(MessageSummary, MessageBody)> = NAMES
        .iter()
        .zip(0i64..)
        .map(|(n, rank)| mail_of(n, now, rank))
        .collect();
    if let Ok(mut st) = s.store.lock() {
        let list: Vec<MessageSummary> = mails.iter().map(|(m, _)| m.clone()).collect();
        if let Err(e) = st.upsert_messages(&list) {
            tracing::warn!("stress mails: {e}");
        }
        for (_, b) in &mails {
            if b.id != "stress-smime"
                && let Err(e) = st.put_body(b)
            {
                tracing::warn!("stress body: {e}");
            }
        }
        if let Ok(json) = serde_json::to_string(&attachments())
            && let Err(e) = st.put_att_list("stress-big", &json)
        {
            tracing::warn!("stress attachments: {e}");
        }
    }
    tracing::info!("stress mails made in {} ms", t.elapsed().as_millis());
    s.invites.insert(
        "stress-sender".into(),
        mail::extras::MailExtras {
            sender: mail::extras::SenderCheck::Failed { reason: "spf=fail".into() },
            sender_info: mail::extras::SenderInfo {
                auth: outlook_core::sender_auth::details(
                    "mx.example.com; spf=fail smtp.mailfrom=bulk.example.net; dkim=none; dmarc=fail",
                ),
                return_path: Some("bounce@bulk.example.net".into()),
                reply_to: None,
            },
            ..Default::default()
        },
    );
    s.invites.insert(
        "stress-invite".into(),
        mail::extras::MailExtras {
            // stress-invite-cancel shows the card of a canceled meeting, -proposal the
            // answer mail of a attendee with a new time (organizer side), -noprop a
            // meeting where the organizer allows no new times
            event: Some(mail::calendar::Event {
                is_cancelled: parts.contains(&"cancel"),
                is_organizer: parts.contains(&"proposal"),
                new_times_off: parts.contains(&"noprop"),
                online_meeting_url: Some("https://teams.example.com/meet".into()),
                ..invite_event(now)
            }),
            proposal: parts.contains(&"proposal").then(|| {
                let e = invite_event(now);
                mail::calendar::Proposal { start: e.start + 86400, end: e.end + 86400 }
            }),
            ..Default::default()
        },
    );
    if parts.contains(&"light") {
        s.update_settings(|st| st.appearance.shade = ::settings::Shade::Light, cx);
    } else if parts.contains(&"dark") {
        s.update_settings(|st| st.appearance.shade = ::settings::Shade::Dark, cx);
    }
    s.refresh_lists(cx);
    let id = format!("stress-{name}");
    if name == "smime" {
        crate::demo_smime::setup(s, "smime-mail", cx);
    } else {
        s.open_message(id.clone(), cx);
    }
    if parts.contains(&"window") {
        s.open_mail_window(id, cx);
    } else if parts.contains(&"reply") {
        s.open_compose(mail::ComposeKind::Reply(id), cx);
    } else if parts.contains(&"replyall") {
        s.open_compose(mail::ComposeKind::ReplyAll(id), cx);
    } else if parts.contains(&"forward") {
        s.open_compose(mail::ComposeKind::Forward(id), cx);
    }
    cx.notify();
    true
}
