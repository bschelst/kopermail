// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! --demo-open=pst-open (a made up .pst opened in the folder pane, a mail of it shown) and
//! pst-export (the export popup halfway). Made up mails in a file in the cache folder.

use std::collections::HashSet;
use std::path::Path;

use gpui::Context;
use pstmail::{ExportMail, PstWriter};

use super::jobs::{DialogKind, Job, PstDialog};
use crate::state::Shell;

fn demo_mail(subject: &str, from: &str, body: &str, file: bool, read: bool) -> ExportMail {
    let head = format!(
        "From: {from}\r\nTo: Alex Morgan <you@example.com>\r\nSubject: {subject}\r\nDate: Mon, 30 Nov 2026 09:15:00 +0100\r\nMIME-Version: 1.0\r\n"
    );
    let html = format!("Content-Type: text/html; charset=utf-8\r\n\r\n<p>{body}</p><p>Groeten,<br>{from}</p>\r\n");
    let mime = if file {
        format!(
            "{head}Content-Type: multipart/mixed; boundary=\"d1\"\r\n\r\n--d1\r\n{html}--d1\r\nContent-Type: application/pdf; name=\"offerte-2026.pdf\"\r\n\
             Content-Disposition: attachment; filename=\"offerte-2026.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--d1--\r\n"
        )
    } else {
        format!("{head}{html}")
    };
    ExportMail { mime: mime.into_bytes(), read, flagged: !read && file, draft: false, received: 0 }
}

fn write_demo(path: &Path) -> anyhow::Result<()> {
    let mut w = PstWriter::create(path, "Archief 2019")?;
    w.folder(&["Inbox".into()])?;
    let mails = [
        ("Offerte renovatie keuken", "Jan Peeters <jan@bouwbedrijf.example>", "In bijlage de offerte zoals besproken.", true, false),
        ("Verslag vergadering 12 maart", "Els Maes <els@example.org>", "Hierbij het verslag van de vergadering.", false, true),
        ("Factuur 2019-0042", "Boekhouding <factuur@example.com>", "Uw factuur voor maart staat klaar.", true, true),
        ("Re: planning zomer", "Tom Claes <tom@example.org>", "Ik ben weg van 1 tot 15 juli.", false, true),
        ("Nieuwsbrief april", "Vereniging <info@vereniging.example>", "Alle activiteiten van deze maand.", false, true),
    ];
    for (s, f, b, file, read) in mails {
        w.add(&demo_mail(s, f, b, file, read))?;
    }
    w.folder(&["Projecten".into(), "Verbouwing".into()])?;
    w.add(&demo_mail("Plannen architect", "Architect <studio@example.com>", "De nieuwe plannen.", true, true))?;
    w.folder(&["Sent Items".into()])?;
    w.add(&demo_mail("Bevestiging afspraak", "Alex Morgan <you@example.com>", "Tot dinsdag.", false, true))?;
    w.finish()?;
    Ok(())
}

/// a name for the demo account, else the dialog has only "your account" to show
fn demo_me(s: &mut Shell) {
    s.account = Some(("Alex Morgan".into(), "you@example.com".into()));
}

pub(crate) fn run(s: &mut Shell, what: &str, cx: &mut Context<Shell>) -> bool {
    match what {
        "pst-open" => {
            // KOPERMAIL_DEMO_PST opens a .pst you have in stead of the made up one, to try real files
            if let Some(real) = std::env::var_os("KOPERMAIL_DEMO_PST").filter(|p| !p.is_empty()) {
                s.pst.demo_show = true;
                s.open_pst_path(real.into(), cx);
                return true;
            }
            let dir = match settings::project_dirs() {
                Ok(d) => d.cache_dir().to_path_buf(),
                Err(_) => std::env::temp_dir(),
            };
            let path = dir.join("demo-archief.pst");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::remove_file(&path);
            if let Err(e) = write_demo(&path) {
                tracing::warn!("demo pst not made: {e:#}");
                return true;
            }
            s.pst.demo_show = true;
            s.open_pst_path(path, cx);
            true
        }
        "pst-export" => {
            demo_me(s);
            let picked: HashSet<String> = s.folders.iter().take(3).map(|f| f.id.clone()).collect();
            s.pst.dialog = Some(PstDialog { kind: DialogKind::Export, picked, target: None, error: None });
            s.pst.job = Some(Job::demo("Exporting to /home/alex/Documents/Work.pst", 128, 340, 2));
            cx.notify();
            true
        }
        "pst-export-pick" => {
            demo_me(s);
            let picked: HashSet<String> = s.folders.iter().take(2).map(|f| f.id.clone()).collect();
            s.pst.dialog = Some(PstDialog { kind: DialogKind::Export, picked, target: None, error: None });
            cx.notify();
            true
        }
        _ => false,
    }
}
