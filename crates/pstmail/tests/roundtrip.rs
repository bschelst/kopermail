// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Export to a .pst and read it back: same folders, mail count, subjects, attachments,
//! read and flag state. And damaged files: they error, never panic or hang.

use std::path::Path;

use pstmail::{Cancel, ExportMail, PstWriter};

fn mime(subject: &str, with_file: bool, html: bool) -> Vec<u8> {
    let body = if html {
        "Content-Type: text/html; charset=utf-8\r\n\r\n<p>Hallo <b>wereld</b></p>\r\n".to_owned()
    } else {
        "Content-Type: text/plain; charset=utf-8\r\n\r\nGewoon tekst, café.\r\n".to_owned()
    };
    let head = format!(
        "From: \"Ann Peeters\" <ann@example.org>\r\nTo: Bob <bob@example.org>\r\nCc: cid@example.org\r\n\
         Subject: {subject}\r\nDate: Tue, 1 Dec 2026 10:00:00 +0000\r\nMessage-ID: <{subject}@example.org>\r\nMIME-Version: 1.0\r\n"
    );
    if !with_file {
        return format!("{head}{body}").into_bytes();
    }
    format!(
        "{head}Content-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\n{body}--b1\r\n\
         Content-Type: application/pdf; name=\"report.pdf\"\r\nContent-Disposition: attachment; filename=\"report.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--b1--\r\n"
    )
    .into_bytes()
}

fn mail(subject: &str, read: bool, flagged: bool, file: bool) -> ExportMail {
    ExportMail { mime: mime(subject, file, !file), read, flagged, draft: false, received: 0 }
}

fn export(path: &Path) {
    let mut w = PstWriter::create(path, "Test export").unwrap();
    w.folder(&["Inbox".into()]).unwrap();
    for i in 0..70 {
        w.add(&mail(&format!("Inbox mail {i}"), i % 2 == 0, i == 3, i % 10 == 0)).unwrap();
    }
    w.folder(&["Work".into(), "Projects".into()]).unwrap();
    w.add(&mail("Projectplan Ω", false, true, true)).unwrap();
    w.folder(&["Empty".into()]).unwrap();
    // not a mail at all: skipped, the rest goes on
    w.add(&ExportMail { mime: Vec::new(), read: true, flagged: false, draft: false, received: 0 }).unwrap();
    let done = w.finish().unwrap();
    assert_eq!((done.written, done.skipped), (71, 1));
}

#[test]
fn export_then_import_gives_the_same_mail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.pst");
    export(&path);
    assert!(!dir.path().join("out.pst.part").exists());

    let info = pstmail::open_info(&path).unwrap();
    assert_eq!(info.name, "Test export");
    let folders = pstmail::folders(&path).unwrap();
    let by_name = |n: &str| folders.iter().find(|f| f.name == n).unwrap_or_else(|| panic!("no folder {n}"));
    let inbox = by_name("Inbox");
    let work = by_name("Work");
    let projects = by_name("Projects");
    assert_eq!(projects.parent, Some(work.nid));
    by_name("Empty");
    assert_eq!((inbox.total, inbox.unread), (70, 35));

    let cancel = Cancel::default();
    let (list, more) = pstmail::list_messages(&path, 0, inbox.nid, &cancel).unwrap();
    assert!(!more);
    assert_eq!(list.len(), 70);
    assert_eq!(list.iter().filter(|m| m.is_read).count(), 35);
    assert_eq!(list.iter().filter(|m| m.has_attachments).count(), 7);
    let m3 = list.iter().find(|m| m.subject == "Inbox mail 3").unwrap();
    assert!(m3.flagged && !m3.is_read);
    assert_eq!(m3.from, "Ann Peeters");
    assert_eq!(m3.received, 1_796_119_200);

    let (plist, _) = pstmail::list_messages(&path, 0, projects.nid, &cancel).unwrap();
    assert_eq!(plist.len(), 1);
    assert_eq!(plist[0].subject, "Projectplan Ω");
    let Some(pstmail::PstId::Mail { nid, .. }) = pstmail::parse_id(&plist[0].id) else { panic!() };
    let opened = pstmail::open_mail(&path, 0, nid).unwrap();
    assert_eq!(opened.body.to, vec!["Bob <bob@example.org>"]);
    assert_eq!(opened.body.cc, vec!["cid@example.org"]);
    assert!(opened.body.from.contains("ann@example.org"));
    assert!(opened.body.text.contains("café"));
    assert_eq!(opened.attachments.len(), 1);
    let a = &opened.attachments[0];
    assert_eq!((a.name.as_str(), a.content_type.as_str()), ("report.pdf", "application/pdf"));
    let (name, bytes) = pstmail::attachment_bytes(&path, nid, &a.id).unwrap();
    assert_eq!((name.as_str(), bytes.as_slice()), ("report.pdf", &b"%PDF-1.4\n"[..]));

    // and as mime again, for a copy into an account
    let again = pstmail::mail_as_mime(&path, nid).unwrap();
    assert!(again.flagged && !again.read);
    let text = String::from_utf8_lossy(&again.bytes);
    assert!(text.contains("Subject: Projectplan"), "{text}");
    assert!(text.contains("report.pdf"));

    let html_mail = list.iter().find(|m| m.subject == "Inbox mail 1").unwrap();
    let Some(pstmail::PstId::Mail { nid, .. }) = pstmail::parse_id(&html_mail.id) else { panic!() };
    let opened = pstmail::open_mail(&path, 0, nid).unwrap();
    assert!(opened.body.html.as_deref().unwrap_or_default().contains("<b>wereld</b>"));

    let hits = pstmail::search(&path, 0, "projectplan", 50, &cancel).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(pstmail::search(&path, 0, "inbox mail", 500, &cancel).unwrap().len(), 70);
    assert_eq!(pstmail::folder_mail_nids(&path, inbox.nid).unwrap().len(), 70);
}

#[test]
fn an_inline_picture_stays_inline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inline.pst");
    let mime = "From: a@example.org\r\nTo: b@example.org\r\nSubject: picture\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/related; boundary=\"r1\"\r\n\r\n--r1\r\n\
        Content-Type: text/html; charset=utf-8\r\n\r\n<p>see <img src=\"cid:img1@x\"></p>\r\n--r1\r\n\
        Content-Type: image/png; name=\"dot.png\"\r\nContent-ID: <img1@x>\r\nContent-Disposition: inline; filename=\"dot.png\"\r\n\
        Content-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n--r1--\r\n";
    let mut w = PstWriter::create(&path, "x").unwrap();
    w.add(&ExportMail { mime: mime.as_bytes().to_vec(), read: true, flagged: false, draft: false, received: 0 }).unwrap();
    w.finish().unwrap();
    let folder = pstmail::folders(&path).unwrap().into_iter().find(|f| f.name == "Inbox").unwrap();
    let (list, _) = pstmail::list_messages(&path, 0, folder.nid, &Cancel::default()).unwrap();
    let Some(pstmail::PstId::Mail { nid, .. }) = pstmail::parse_id(&list[0].id) else { panic!() };
    let opened = pstmail::open_mail(&path, 0, nid).unwrap();
    let a = &opened.attachments[0];
    assert!(a.inline, "{a:?}");
    assert_eq!(a.content_id.as_deref(), Some("img1@x"));
    let html = opened.body.html.unwrap_or_default();
    assert!(html.contains("data:image/png;base64,iVBORw0KGgo="), "{html}");
}

#[test]
fn a_stopped_export_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stopped.pst");
    {
        let mut w = PstWriter::create(&path, "x").unwrap();
        w.add(&mail("one", true, false, false)).unwrap();
    }
    assert!(!path.exists());
    assert!(!dir.path().join("stopped.pst.part").exists());
}

/// Reads all a file gives; every call returns, a damaged file only gives errors.
fn read_everything(path: &Path) {
    let cancel = Cancel::default();
    let _ = pstmail::open_info(path);
    let Ok(folders) = pstmail::folders(path) else { return };
    for f in folders {
        let Ok((list, _)) = pstmail::list_messages(path, 0, f.nid, &cancel) else { continue };
        for m in list.iter().take(20) {
            let Some(pstmail::PstId::Mail { nid, .. }) = pstmail::parse_id(&m.id) else { continue };
            if let Ok(o) = pstmail::open_mail(path, 0, nid) {
                for a in &o.attachments {
                    let _ = pstmail::attachment_bytes(path, nid, &a.id);
                }
            }
            let _ = pstmail::mail_as_mime(path, nid);
        }
    }
    let _ = pstmail::search(path, 0, "mail", 10, &cancel);
}

#[test]
fn damaged_files_error_and_end() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good.pst");
    export(&good);
    let bytes = std::fs::read(&good).unwrap();
    let bad = dir.path().join("bad.pst");
    let started = std::time::Instant::now();
    // cut short at many places
    for len in (0..bytes.len()).step_by(bytes.len() / 40 + 1) {
        std::fs::write(&bad, &bytes[..len]).unwrap();
        read_everything(&bad);
    }
    // bytes changed at random
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..60 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + next() % 24 {
            let at = (next() % damaged.len() as u64) as usize;
            damaged[at] = next() as u8;
        }
        std::fs::write(&bad, &damaged).unwrap();
        read_everything(&bad);
    }
    for junk in [&b""[..], b"!BDN", &[0u8; 4096], &[0xFFu8; 70_000]] {
        std::fs::write(&bad, junk).unwrap();
        assert!(pstmail::open_info(&bad).is_err());
        read_everything(&bad);
    }
    assert!(started.elapsed().as_secs() < 120, "reading damaged files took too long");
}
