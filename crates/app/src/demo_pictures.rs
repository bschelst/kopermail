// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! --demo-open=pictures[-light|-dark][-window|-viewer][-translate] and
//! attachments-cards[-light|-dark][-window]: a made-up mail with pictures in the text
//! (a wide console screenshot, a photo) and picture files, and one with a file of every
//! kind for the attachment cards. All names and addresses are made up (example.com).

use base64::Engine as _;
use gpui::Context;
use mail::attachments::AttachmentInfo;
use outlook_core::{MessageBody, MessageSummary};

use crate::state::Shell;

const PICS_ID: &str = "demo-pictures";
const CARDS_ID: &str = "demo-att-cards";

fn png(img: image::RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    // writing a png to memory does not fail
    let _ = img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png);
    out
}

fn jpg(img: image::RgbaImage) -> Vec<u8> {
    let rgb = image::DynamicImage::ImageRgba8(img).into_rgb8();
    let mut out = Vec::new();
    let _ = rgb.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Jpeg);
    out
}

/// A made-up terminal: dark, lines of "text" as coloured bars, wider than the pane.
pub(crate) fn console_shot(w: u32, h: u32) -> Vec<u8> {
    png(image::RgbaImage::from_fn(w, h, |x, y| {
        let row = y / 18;
        let in_line = y % 18 > 4 && y % 18 < 13;
        // each line its own length, a prompt in green at the start
        let len = 120 + (row * 97 % 900);
        let c = if y < 28 {
            [60, 60, 66]
        } else if in_line && x > 16 && x < 16 + 70 {
            [80, 200, 120]
        } else if in_line && x > 96 && x < 96 + len && (x / 9) % 7 != 0 {
            if row % 5 == 3 { [230, 180, 80] } else { [200, 205, 210] }
        } else {
            [24, 26, 30]
        };
        // the three dots of the title bar
        let dot = |cx: u32| (x as i32 - cx as i32).pow(2) + (y as i32 - 14).pow(2) < 30;
        let c = if dot(18) {
            [235, 90, 80]
        } else if dot(38) {
            [240, 190, 60]
        } else if dot(58) {
            [90, 200, 90]
        } else {
            c
        };
        image::Rgba([c[0], c[1], c[2], 255])
    }))
}

/// A made-up chart picture, tall, as jpg.
fn chart(w: u32, h: u32) -> Vec<u8> {
    jpg(image::RgbaImage::from_fn(w, h, |x, y| {
        let bar = x / (w / 8);
        let top = h - (h / 10) * (1 + (bar * 37 % 8));
        let c = if y >= top && x % (w / 8) > 8 {
            [15 + (bar * 20) as u8, 108, 189]
        } else if y % 60 == 0 {
            [220, 220, 220]
        } else {
            [250, 250, 248]
        };
        image::Rgba([c[0], c[1], c[2], 255])
    }))
}

fn data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

fn att(id: &str, name: &str, ct: &str, size: u64) -> AttachmentInfo {
    AttachmentInfo {
        id: id.into(),
        name: name.into(),
        content_type: ct.into(),
        size,
        inline: false,
        is_item: false,
        content_id: None,
        link: None,
    }
}

fn pictures_mail(now: i64) -> (MessageSummary, MessageBody) {
    let shot = data_url(&console_shot(1400, 520));
    let photo = data_url(&crate::demo::sample_picture());
    let html = format!(
        "<div>Hi Alex,</div><div><br></div>\
         <div>The deploy failed again on the build server, see the console below:</div>\
         <div><img src='{shot}' width='1400' height='520'></div><div><br></div>\
         <div>And the view from the harbour office this morning \
         <img src='{photo}' width='240' height='160'> not bad for a Monday.</div>\
         <div><br></div><div class='WordSection1'><p class='MsoNormal'>Pasted from the desktop app:</p>\
         <p class='MsoNormal'><img width='1400' height='520' style='width:14.5833in;height:5.4166in' \
         id='Picture_x0020_1' src='{shot}'></p></div>\
         <div><br></div><div>Two pictures from the crane are attached too.</div>\
         <div><br></div><div>Greetings,</div><div>Sam</div>"
    );
    mail_pair(PICS_ID, "Build server console and harbour photos", html, now)
}

fn mail_pair(id: &str, subject: &str, html: String, now: i64) -> (MessageSummary, MessageBody) {
    let from = "Sam Example <sam@example.com>";
    let summary = MessageSummary {
        id: id.into(),
        folder_id: "inbox".into(),
        subject: subject.into(),
        from: "Sam Example".into(),
        from_address: "sam@example.com".into(),
        preview: "The deploy failed again on the build server".into(),
        received: now,
        is_read: false,
        has_attachments: true,
        conversation_id: id.into(),
        to: "Alex Morgan <you@example.com>".into(),
        focused: true,
        ..MessageSummary::default()
    };
    let body = MessageBody {
        id: id.into(),
        from: from.into(),
        to: vec![
            "Alex Morgan <you@example.com>".into(),
            "Robin Peeters <robin.peeters@example.com>".into(),
        ],
        cc: vec!["Kim De Smet <kim.desmet@example.com>".into()],
        text: mail::format::html_to_text(&html),
        html: Some(html),
        ..MessageBody::default()
    };
    (summary, body)
}

/// the files of the cards mail: every kind once, long names, a cloud file
fn card_files() -> Vec<(AttachmentInfo, Option<Vec<u8>>)> {
    let photo = crate::demo::sample_picture();
    let shot = console_shot(1920, 1080);
    vec![
        (att("c1", "Quarterly_report_for_the_harbour_board_final_v2.docx", "", 284_311), None),
        (att("c2", "Berth planning week 49.xlsx", "", 91_004), None),
        (att("c3", "Crane safety training.pptx", "", 9_812_000), None),
        (att("c4", "Signed contract Example Freight.pdf", "", 1_204_331), Some(b"%PDF-1.4 made up".to_vec())),
        (att("c5", "logs-build-server-2026-12-02.zip", "", 3_402_100), None),
        (att("c6", "harbour-view.png", "image/png", photo.len() as u64), Some(photo)),
        (att("c7", "console-full-screen.png", "image/png", shot.len() as u64), Some(shot)),
        (att("c8", "chart.jpg", "image/jpeg", 0), Some(chart(900, 1300))),
        (att("c9", "readme.txt", "", 2_048), Some(b"Made up notes, nothing to see.".to_vec())),
        (att("c10", "voice-message.m4a", "", 812_331), None),
        (att("c11", "walkthrough.mp4", "", 5_900_000), None),
        (att("c12", "Crane planning.ics", "", 1_204), None),
        (att("c13", "RE Container 4711.eml", "", 48_221), None),
        (att("c14", "firmware.bin", "", 180_000_000), None),
    ]
}

fn picture_files() -> Vec<(AttachmentInfo, Option<Vec<u8>>)> {
    let shot = console_shot(1920, 1080);
    let ch = chart(900, 1300);
    vec![
        (att("p1", "crane-north.png", "image/png", shot.len() as u64), Some(shot)),
        (att("p2", "crane-chart.jpg", "image/jpeg", ch.len() as u64), Some(ch)),
        (att("p3", "Crane inspection report.pdf", "", 220_311), None),
    ]
}

fn store_mail(s: &mut Shell, m: &(MessageSummary, MessageBody), files: Vec<(AttachmentInfo, Option<Vec<u8>>)>) {
    let Ok(mut st) = s.store.lock() else { return };
    if let Err(e) = st.upsert_messages(std::slice::from_ref(&m.0)) {
        tracing::warn!("demo pictures: {e}");
    }
    if let Err(e) = st.put_body(&m.1) {
        tracing::warn!("demo pictures body: {e}");
    }
    let mut list = Vec::new();
    for (mut a, bytes) in files {
        if let Some(b) = bytes {
            if a.size == 0 {
                a.size = b.len() as u64;
            }
            if let Err(e) = st.put_att_file(&m.0.id, &a.id, &b) {
                tracing::warn!("demo picture file: {e}");
            }
        }
        list.push(a);
    }
    if let Ok(json) = serde_json::to_string(&list)
        && let Err(e) = st.put_att_list(&m.0.id, &json)
    {
        tracing::warn!("demo picture list: {e}");
    }
}

/// True when `open` was one of ours.
pub(crate) fn run(s: &mut Shell, open: &str, cx: &mut Context<Shell>) -> bool {
    let (base, rest) = match open.split_once('-') {
        Some(("pictures", r)) => ("pictures", r),
        _ if open == "pictures" => ("pictures", ""),
        _ if open.starts_with("attachments-cards") => {
            ("cards", open.trim_start_matches("attachments-cards").trim_start_matches('-'))
        }
        _ => return false,
    };
    let parts: Vec<&str> = rest.split('-').collect();
    let now = chrono::Utc::now().timestamp();
    let pics = pictures_mail(now);
    let cards = mail_pair(
        CARDS_ID,
        "Files for the board meeting",
        "<div>Hi Alex,</div><div><br></div><div>All the files for Thursday are attached.</div>\
         <div><br></div><div>Sam</div>"
            .into(),
        now - 60,
    );
    store_mail(s, &pics, picture_files());
    store_mail(s, &cards, card_files());
    if parts.contains(&"light") {
        s.update_settings(|st| st.appearance.shade = ::settings::Shade::Light, cx);
    } else if parts.contains(&"dark") {
        s.update_settings(|st| st.appearance.shade = ::settings::Shade::Dark, cx);
    }
    // a translation service, so Translate shows in the ... menus (demo sends nothing)
    if parts.contains(&"translate") {
        s.update_settings(
            |st| {
                st.translate.provider = ::settings::TranslateProvider::Libre;
                st.translate.libre_url = "https://translate.example.org".into();
            },
            cx,
        );
    }
    s.refresh_lists(cx);
    let id = if base == "pictures" { PICS_ID } else { CARDS_ID };
    s.open_message(id.to_owned(), cx);
    if parts.contains(&"window") {
        s.open_mail_window(id.to_owned(), cx);
    }
    if parts.contains(&"viewer") {
        let pics = vec![crate::picviewer::ViewerPic {
            name: "console.png".into(),
            source: crate::picviewer::PicSource::Bytes(std::sync::Arc::new(console_shot(1400, 520))),
        }];
        s.open_viewer_demo(pics, cx);
    }
    cx.notify();
    true
}
