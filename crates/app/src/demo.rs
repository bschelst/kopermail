// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Made-up mailbox for --demo, used to check the layout without a real account.

use outlook_core::{Folder, MessageBody, MessageSummary};
use store::Store;

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

pub fn seed(store: &mut Store, now: i64) -> store::Result<()> {
    let folders = [
        ("inbox", "Inbox", 4),
        ("drafts", "Drafts", 0),
        ("sent", "Sent Items", 0),
        ("deleted", "Deleted Items", 0),
        ("archive", "Archive", 0),
        ("junk", "Junk Email", 1),
        ("p-alpha", "Project Alpha", 2),
        ("news", "Newsletters", 7),
    ];
    let list: Vec<Folder> = folders
        .iter()
        .map(|(id, name, unread)| Folder {
            total: 0,
            id: (*id).into(),
            name: (*name).into(),
            unread: *unread,
            // a subfolder, so the tree shows in the demo too
            parent_id: (*id == "p-alpha").then(|| "inbox".to_owned()),
        })
        .collect();
    store.upsert_folders(&list)?;
    let ranks: Vec<(String, u32)> = ["inbox", "drafts", "sent", "deleted", "junk", "archive"]
        .iter()
        .zip(0u32..)
        .map(|(id, r)| ((*id).into(), r))
        .collect();
    store.set_folder_ranks(&ranks)?;

    let rows = [
        (
            "Team Lead",
            "Planning for next sprint",
            "Hi all, attached is the draft plan for next sprint. Please add your estimates before Thursday so we can lock the scope.",
            1,
            false,
            true,
            true,
        ),
        (
            "Service Desk",
            "Ticket 4711 assigned to your group",
            "A new ticket was assigned to your group. Priority: high. Please pick it up within four hours.",
            3,
            false,
            false,
            false,
        ),
        (
            "Facilities",
            "Office closed on Friday",
            "The office is closed this Friday for maintenance. Remote work is expected for everybody.",
            6,
            true,
            false,
            false,
        ),
        (
            "Alex Mertens",
            "Re: database migration window",
            "Saturday 22:00 works for us. We need roughly two hours, the rollback plan is in the wiki.",
            20,
            false,
            true,
            false,
        ),
        (
            "Cloud Billing",
            "Your monthly invoice is ready",
            "Your invoice for last month is available in the billing portal.",
            2 * 24,
            true,
            false,
            true,
        ),
        (
            "Sam Peeters",
            "Lunch on Wednesday?",
            "Shall we try the new place around the corner? 12:30 suits me.",
            3 * 24,
            true,
            false,
            false,
        ),
        (
            "Security Team",
            "Mandatory phishing training for every employee before the end of the month, contractors and interns included, no exceptions this year",
            "Please complete the yearly training before the end of the month. It takes about twenty minutes.",
            6 * 24,
            true,
            true,
            false,
        ),
        (
            "Newsletter",
            "This week in infrastructure",
            "Ten articles about observability, cost control and on-call rotations that are worth your time.",
            9 * 24,
            true,
            false,
            false,
        ),
    ];
    let mut msgs = Vec::new();
    for (i, (from, subject, preview, hours, read, flagged, att)) in rows.iter().enumerate() {
        msgs.push(MessageSummary {
            id: format!("demo-{i}"),
            folder_id: "inbox".into(),
            subject: (*subject).into(),
            from: (*from).into(),
            preview: (*preview).into(),
            received: now - hours * HOUR,
            is_read: *read,
            flagged: *flagged,
            has_attachments: *att,
            // the billing mail is a phishing one: rn in place of m, to show the warnings
            from_address: if *from == "Cloud Billing" {
                PHISH_SENDER.into()
            } else {
                format!("{}@example.com", from.to_lowercase().replace(' ', "."))
            },
            conversation_id: if i < 2 {
                "demo-thread".into()
            } else {
                format!("c{i}")
            },
            categories: if i == 0 {
                vec!["Project".into()]
            } else {
                Vec::new()
            },
            focused: !from.contains("Newsletter"),
            high_importance: i == 1,
            // made up, the Size column needs something to show
            size: 6_000 + preview.len() as u64 * 211 + if *att { 350_000 } else { 0 },
            ..MessageSummary::default()
        });
    }
    // my answer in Sent Items, so the demo thread has 3 mails over two folders
    msgs.push(MessageSummary {
        id: "demo-sent-0".into(),
        folder_id: "sent".into(),
        subject: "Re: Planning for next sprint".into(),
        from: "You".into(),
        to: "Team Lead <team.lead@example.com>".into(),
        preview: "Estimates are in the sheet, the migration takes two days.".into(),
        received: now - 3 * HOUR,
        is_read: true,
        from_address: "you@example.com".into(),
        conversation_id: "demo-thread".into(),
        verb: 0,
        size: 18_400,
        ..MessageSummary::default()
    });
    for i in 0..6 {
        msgs.push(MessageSummary {
            id: format!("demo-alpha-{i}"),
            folder_id: "p-alpha".into(),
            subject: format!("Alpha status update {}", i + 1),
            from: "Project Office".into(),
            preview: "Status is green, two risks remain open, see the attached report.".into(),
            received: now - (i as i64 + 1) * 2 * DAY,
            is_read: i > 1,
            flagged: false,
            has_attachments: i == 0,
            from_address: "office@example.com".into(),
            conversation_id: format!("alpha-{i}"),
            ..MessageSummary::default()
        });
    }
    store.upsert_messages(&msgs)
}

/// The newsletter can be left, the migration mail asks a read receipt.
pub fn list_extras() -> Vec<(String, mail::extras::MailExtras)> {
    let news = mail::unsubscribe::parse(
        "<mailto:leave@news.example.com?subject=unsubscribe>, <https://news.example.com/u?id=4711>",
        Some("List-Unsubscribe=One-Click"),
    );
    let receipt = mail::receipt::ReceiptAsk {
        to: "alex.mertens@example.com".into(),
        matches_sender: true,
    };
    vec![
        (
            "demo-7".into(),
            mail::extras::MailExtras { unsubscribe: news, ..Default::default() },
        ),
        (
            "demo-3".into(),
            mail::extras::MailExtras {
                receipt: Some(receipt),
                message_id: Some("<migration-1@example.com>".into()),
                ..Default::default()
            },
        ),
        // outlook reactions: two likes (one of them mine) and a heart
        (
            "demo-2".into(),
            mail::extras::MailExtras {
                reactions: Some(demo_reactions()),
                ..Default::default()
            },
        ),
        // the receipt would go to an other address then the sender: only asked, never sent by itself
        (
            "demo-4".into(),
            mail::extras::MailExtras {
                receipt: Some(mail::receipt::ReceiptAsk {
                    to: "track@mailer.example.net".into(),
                    matches_sender: false,
                }),
                ..Default::default()
            },
        ),
    ]
}

/// The reactions of the demo mail, as the summary of exchange would give them.
pub fn demo_reactions() -> mail::reactions::Reactions {
    use mail::reactions::{ReactionKind, Reactor};
    let at = chrono::Utc::now().timestamp() - 3600;
    let who = |name: &str, address: &str, kind| Reactor {
        name: name.into(),
        address: address.into(),
        kind,
        at: Some(at),
    };
    mail::reactions::Reactions {
        total: 3,
        counts: vec![(ReactionKind::Like, 2), (ReactionKind::Heart, 1)],
        mine: Some(ReactionKind::Like),
        who: vec![
            who("Ann Peeters", "ann.peeters@example.com", ReactionKind::Like),
            who("You", "you@example.com", ReactionKind::Like),
            who("Bram Claes", "bram.claes@example.com", ReactionKind::Heart),
        ],
    }
}

/// A made-up body, html for the first mail so the rich reader shows in screenshots.
/// the sender of the made-up phishing mail, it only looks like example.com
const PHISH_SENDER: &str = "billing@exarnple.com";

/// A phishing mail: the link text says example.com, the link goes somewhere else.
fn phish_html(preview: &str) -> String {
    format!(
        "<div style='font-family:Segoe UI,Arial,sans-serif'><p>Dear customer,</p><p>{preview}</p>\
         <p>Pay before Friday to keep your account: \
         <a href='https://billing-portal.example.net/pay?id=8812'>www.example.com/billing</a></p>\
         <p>Cloud Billing</p></div>"
    )
}

pub fn body_for(m: &MessageSummary) -> MessageBody {
    if m.from_address == PHISH_SENDER {
        let html = phish_html(&m.preview);
        return MessageBody {
            id: m.id.clone(),
            to: vec!["you@example.com".into()],
            from: format!("{} <{}>", m.from, m.from_address),
            text: mail::format::html_to_text(&html),
            html: Some(html),
            ..MessageBody::default()
        };
    }
    // a reply with the old mail under it, for the button that folds it
    if m.id == "demo-3" {
        let html = format!(
            "<div style='font-family:Segoe UI,Arial,sans-serif'><p>Hi,</p><p>{}</p><p>Regards</p></div>\
             <hr><div id='divRplyFwdMsg'><b>From:</b> You<br><b>Sent:</b> yesterday<br>\
             <b>Subject:</b> {}</div><div><p>This is the old mail, it is folded away.</p>\
             <p>With a second line.</p></div>",
            m.preview, m.subject
        );
        return MessageBody {
            id: m.id.clone(),
            to: vec!["you@example.com".into()],
            from: format!("{} <{}>", m.from, m.from_address),
            text: mail::format::html_to_text(&html),
            html: Some(html),
            ..MessageBody::default()
        };
    }
    let html = (m.id == "demo-0").then(|| {
        format!(
            "<div style='font-family:Segoe UI,Arial,sans-serif'>\
             <table width='100%' cellpadding='0' cellspacing='0' style='background:#0f6cbd'>\
             <tr><td style='padding:18px 22px;color:#fff;font-size:20px;font-weight:600'>\
             Sprint planning</td></tr></table>\
             <p>Hi all,</p><p>{}</p>\
             <table cellpadding='6' style='border-collapse:collapse;border:1px solid #d0d0d0'>\
             <tr style='background:#f3f3f3'><th align='left'>Item</th><th align='left'>Owner</th>\
             <th align='left'>Due</th></tr>\
             <tr><td>Scope freeze</td><td>Team Lead</td><td style='color:#c50f1f'><b>Thursday</b></td></tr>\
             <tr><td>Estimates</td><td>Everyone</td><td>Wednesday</td></tr></table>\
             <p style='margin:22px 0'><a href='https://example.com/plan?utm_source=mail&amp;utm_campaign=sprint' \
             style='background:#0f6cbd;color:#fff;padding:10px 18px;text-decoration:none;\
             border-radius:4px'>Open the plan</a></p>\
             <p>Thanks,<br><i>Team Lead</i></p>\
             <img src='https://t.example.com/open.gif?u=1' width='1' height='1'></div>",
            m.preview
        )
    });
    let text = html
        .as_deref()
        .map(mail::format::html_to_text)
        .unwrap_or_else(|| m.preview.clone());
    MessageBody {
        id: m.id.clone(),
        to: vec!["you@example.com".into()],
        from: format!("{} <{}>", m.from, m.from_address),
        text,
        html,
        ..MessageBody::default()
    }
}

/// id of the one made-up calendar in --demo
pub const DEMO_CALENDAR: &str = "demo-cal";

/// "My calendars" of the demo, one calendar the events below are in.
pub fn calendars() -> Vec<mail::calendar::Calendar> {
    vec![mail::calendar::Calendar {
        id: DEMO_CALENDAR.into(),
        name: "Calendar".into(),
        color: "Auto".into(),
        can_edit: true,
        is_default: true,
    }]
}

/// A few made-up events around now for the calendar in --demo.
pub fn calendar_events(now: i64) -> Vec<mail::calendar::Event> {
    use mail::calendar::{Attendee, Event, Response};
    // on the hour, the grid looks normal then
    let hour = now - now.rem_euclid(HOUR);
    let person = |name: &str, address: &str| Attendee {
        name: name.into(),
        address: address.into(),
        ..Attendee::default()
    };
    vec![
        Event {
            id: "demo-ev-0".into(),
            calendar_id: DEMO_CALENDAR.into(),
            subject: "Sprint review".into(),
            start: hour + 2 * HOUR,
            end: hour + 3 * HOUR,
            location: "Room 2".into(),
            // a teams meeting, the join button and rusty teams can be tried in the demo
            online_meeting_url: Some(
                "https://teams.microsoft.com/l/meetup-join/19%3ameeting_demo%40thread.v2/0".into(),
            ),
            organizer: "Team Lead".into(),
            organizer_address: "team.lead@example.com".into(),
            response: Response::Accepted,
            preview: "We look at what is done and plan the next sprint.".into(),
            attendees: vec![
                person("Team Lead", "team.lead@example.com"),
                person("Alex Mertens", "alex@example.com"),
            ],
            ..Event::default()
        },
        Event {
            id: "demo-ev-1".into(),
            calendar_id: DEMO_CALENDAR.into(),
            subject: "Lunch with Sam".into(),
            start: hour + DAY - 4 * HOUR,
            end: hour + DAY - 3 * HOUR,
            location: "The place around the corner".into(),
            organizer: "You".into(),
            is_organizer: true,
            response: Response::Organizer,
            ..Event::default()
        },
    ]
}

/// A saved event of the form, the demo keeps it in memory only.
pub fn event_from_form(
    e: &mail::calendar::NewEvent,
    id: String,
    calendar_id: String,
) -> mail::calendar::Event {
    use mail::calendar::{Attendee, Event, Response};
    Event {
        id,
        subject: e.subject.clone(),
        start: e.start,
        end: e.end,
        all_day: e.all_day,
        location: e.location.clone(),
        organizer: "You".into(),
        is_organizer: true,
        response: Response::Organizer,
        show_as: e.show_as,
        categories: e.categories.clone(),
        calendar_id,
        preview: mail::format::html_to_text(&e.body_html),
        attendees: e
            .attendees
            .iter()
            .map(|a| Attendee {
                address: mail::bare_address(a).map_or_else(|| a.clone(), str::to_owned),
                ..Attendee::default()
            })
            .collect(),
        ..Event::default()
    }
}

/// To and Cc for --demo-open=compose-many: long made-up names, all example.com.
pub fn many_recipients() -> (Vec<String>, Vec<String>) {
    let to = [
        "Vandenberghe, Margaretha, Logistics BE <margaretha.vandenberghe@example.com>",
        "Oosterhuis, Johannes Frederik <jf.oosterhuis@example.com>",
        "lena.dewachter@example.com",
        "Castellanos Rivera, Ana Lucia <ana.castellanos@example.com>",
        "Pieter-Jan Verhoeven <pj.verhoeven@example.com>",
        "Nakamura, Hiroshi (Planning) <h.nakamura@example.com>",
        "Desmet, Charlotte, Customs Desk <charlotte.desmet@example.com>",
        "Abernathy-Wilson, Theodore <ted.abernathy@example.com>",
    ];
    let cc = [
        "Van Kerckhoven, Annelies, Finance <annelies.vk@example.com>",
        "Mbeki, Thandiwe <thandiwe.mbeki@example.com>",
        "Gruber, Wolfgang Maximilian <w.gruber@example.com>",
        "operations.harbour@example.com",
        "Lindqvist, Sofia Elisabet <sofia.lindqvist@example.com>",
        "O'Sullivan, Ciaran, Warehouse 3 <ciaran.osullivan@example.com>",
        "Fontaine, Benedicte <benedicte.fontaine@example.com>",
        "Kowalczyk, Agnieszka <a.kowalczyk@example.com>",
    ];
    (
        to.iter().map(|s| s.to_string()).collect(),
        cc.iter().map(|s| s.to_string()).collect(),
    )
}

/// A made-up photo for --demo-open=compose-picture: sky, sun and hills, png.
pub fn sample_picture() -> Vec<u8> {
    let (w, h) = (480u32, 320u32);
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32, y as f32);
        let hill1 = 215. + 28. * (fx / 70.).sin();
        let hill2 = 250. + 18. * (fx / 45. + 1.3).cos();
        let sun = ((fx - 360.).powi(2) + (fy - 85.).powi(2)).sqrt();
        let c: [f32; 3] = if fy > hill2 {
            [52. + fy / 12., 120. - (fy - 250.) / 3., 58.]
        } else if fy > hill1 {
            [88., 150. - (fy - 200.) / 4., 82.]
        } else if sun < 34. {
            [255., 214., 102.]
        } else {
            let t = fy / 215.;
            let glow = (1. - (sun / 160.).min(1.)) * 50.;
            [70. + 110. * t + glow, 140. + 70. * t + glow * 0.7, 225. + 15. * t]
        };
        image::Rgba([
            c[0].clamp(0., 255.) as u8,
            c[1].clamp(0., 255.) as u8,
            c[2].clamp(0., 255.) as u8,
            255,
        ])
    });
    let mut png = Vec::new();
    // writing a png to memory does not fail
    let _ = img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
    png
}
