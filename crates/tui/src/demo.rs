// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! --demo: a made-up mailbox in memory, no session and nothing on disk. For trying the
//! keys and for screenshots without real mail on them.

use anyhow::Result;
use outlook_core::{Folder, MessageBody, MessageSummary};
use store::Store;

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

fn folder(id: &str, name: &str, unread: u32, parent: Option<&str>) -> Folder {
    Folder {
        id: id.into(),
        name: name.into(),
        unread,
        parent_id: parent.map(str::to_owned),
        total: 0,
    }
}

struct Mail {
    folder: &'static str,
    from: &'static str,
    address: &'static str,
    subject: &'static str,
    ago: i64,
    read: bool,
    flagged: bool,
    attachment: bool,
    body: &'static str,
}

const MAILS: &[Mail] = &[
    Mail { folder: "inbox", from: "Lena Vos", address: "lena.vos@example.com", subject: "Budget Q1, final numbers", ago: HOUR, read: false, flagged: false, attachment: true,
        body: "Hi Anna,\n\nThe final budget for Q1 is in the attached sheet. The travel line went down a bit, the rest stays as we agreed on Thursday.\n\nCan you check it before Wednesday?\n\nLena" },
    Mail { folder: "inbox", from: "Tom Peeters", address: "tom@example.org", subject: "Lunch Thursday?", ago: HOUR + 13 * 60, read: false, flagged: false, attachment: false,
        body: "Thursday 12:30 at the usual place?\n\nTom" },
    Mail { folder: "inbox", from: "IT Service Desk", address: "servicedesk@example.com", subject: "Planned maintenance Saturday", ago: DAY, read: true, flagged: false, attachment: false,
        body: "The VPN is down on Saturday from 22:00 to 02:00.\n\nNo action needed." },
    Mail { folder: "inbox", from: "Lena Vos", address: "lena.vos@example.com", subject: "Re: budget draft", ago: 3 * DAY, read: true, flagged: true, attachment: true,
        body: "Draft attached, numbers not final yet.\n\nLena" },
    Mail { folder: "inbox", from: "Sara Janssens", address: "sara@example.net", subject: "Photos from the workshop", ago: 4 * DAY, read: true, flagged: false, attachment: false,
        body: "The photos are on the shared drive, folder Workshop 2026.\n\nSara" },
    Mail { folder: "inbox", from: "Newsletter", address: "news@example.com", subject: "December update", ago: 6 * DAY, read: true, flagged: false, attachment: false,
        body: "What is new this month: a calmer inbox, faster search and a few fixes.\n\nRead online: https://example.com/news" },
    Mail { folder: "projects", from: "Ruben De Smet", address: "ruben@example.com", subject: "Kick-off new site", ago: 2 * DAY, read: false, flagged: false, attachment: false,
        body: "Kick-off is planned for Monday 10:00, room 2.\n\nRuben" },
    Mail { folder: "sent", from: "Anna Maes", address: "anna@example.com", subject: "Re: budget draft", ago: 3 * DAY - HOUR, read: true, flagged: false, attachment: false,
        body: "Thanks, I will look at it on Monday.\n\nAnna" },
];

/// The demo mailbox, `now` is the current unix time.
pub fn store(now: i64) -> Result<Store> {
    let mut s = Store::open_in_memory()?;
    let folders = [
        folder("inbox", "Inbox", 2, None),
        folder("projects", "Projects", 1, Some("inbox")),
        folder("drafts", "Drafts", 0, None),
        folder("sent", "Sent Items", 0, None),
        folder("archive", "Archive", 0, None),
        folder("junk", "Junk Email", 0, None),
    ];
    s.upsert_folders(&folders)?;
    let ranks: Vec<(String, u32)> = ["inbox", "drafts", "sent", "archive", "junk"]
        .iter()
        .zip(0..)
        .map(|(id, r)| ((*id).to_owned(), r))
        .collect();
    s.set_folder_ranks(&ranks)?;
    let summaries: Vec<MessageSummary> = MAILS
        .iter()
        .enumerate()
        .map(|(i, m)| MessageSummary {
            id: format!("demo-{i}"),
            folder_id: m.folder.into(),
            subject: m.subject.into(),
            from: m.from.into(),
            from_address: m.address.into(),
            preview: m.body.lines().next().unwrap_or_default().into(),
            received: now - m.ago,
            is_read: m.read,
            flagged: m.flagged,
            has_attachments: m.attachment,
            to: "anna@example.com".into(),
            ..Default::default()
        })
        .collect();
    s.upsert_messages(&summaries)?;
    for (i, m) in MAILS.iter().enumerate() {
        s.put_body(&MessageBody {
            id: format!("demo-{i}"),
            to: vec!["anna@example.com".into()],
            from: m.address.into(),
            text: m.body.into(),
            ..Default::default()
        })?;
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_has_mail_in_its_inbox() {
        let s = store(1_800_000_000).unwrap();
        assert_eq!(s.folders().unwrap().len(), 6);
        assert_eq!(s.messages("inbox", 50).unwrap().len(), 6);
        assert!(s.body("demo-0").unwrap().is_some());
    }
}
