// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Demo files for the preview: the first demo mail gets a made-up PDF, a CSV and a log,
//! kept like files of an offline folder so the preview finds them without a server.

use mail::attachments::AttachmentInfo;
use store::Store;

/// the demo mail with the files
pub(crate) const MAIL: &str = "demo-0";
pub(crate) const PDF_ID: &str = "doc-pdf";

fn att(id: &str, name: &str, ct: &str, size: usize) -> AttachmentInfo {
    AttachmentInfo {
        id: id.into(),
        name: name.into(),
        content_type: ct.into(),
        size: size as u64,
        inline: false,
        is_item: false,
        content_id: None,
        link: None,
    }
}

fn files() -> Vec<(AttachmentInfo, Vec<u8>)> {
    let pdf = docpreview::sample::sample_pdf("Sprint plan week 49", 4);
    let csv = b"Item,Owner,Estimate (days)\r\nScope freeze,Team Lead,1\r\nMigration,Robin,2\r\n\
                Dashboards,Kim,3\r\nRelease notes,Alex,1\r\n"
        .to_vec();
    let log: Vec<u8> = (1..=40)
        .map(|i| format!("2026-12-03 08:{i:02}:11 INFO deploy step {i} of 40 done\n"))
        .collect::<String>()
        .into_bytes();
    vec![
        (att(PDF_ID, "Sprint plan week 49.pdf", "application/pdf", pdf.len()), pdf),
        (att("doc-csv", "estimates.csv", "text/csv", csv.len()), csv),
        (att("doc-log", "deploy.log", "text/plain", log.len()), log),
    ]
}

/// Put the files of the demo mail in the cache.
pub(crate) fn seed(st: &mut Store) {
    let mut list = Vec::new();
    for (a, bytes) in files() {
        if let Err(e) = st.put_att_file(MAIL, &a.id, &bytes) {
            tracing::warn!("demo file: {e}");
        }
        list.push(a);
    }
    match serde_json::to_string(&list) {
        Ok(json) => {
            if let Err(e) = st.put_att_list(MAIL, &json) {
                tracing::warn!("demo file list: {e}");
            }
        }
        Err(e) => tracing::warn!("demo file list: {e}"),
    }
}

/// the PDF of the demo mail, for --demo-open=pdf-preview
pub(crate) fn pdf_info() -> AttachmentInfo {
    files().into_iter().map(|(a, _)| a).find(|a| a.id == PDF_ID).unwrap_or_else(|| att(PDF_ID, "x.pdf", "", 0))
}

/// --demo-open values of the preview and the .mbox export. True when it was one of ours.
pub(crate) fn run(s: &mut crate::state::Shell, open: &str, cx: &mut gpui::Context<crate::state::Shell>) -> bool {
    use crate::mbox_export::MboxJob;
    match open {
        "pdf-preview" | "text-preview" => {
            s.open_message(MAIL.to_owned(), cx);
            let info = if open == "pdf-preview" {
                pdf_info()
            } else {
                files().into_iter().map(|(a, _)| a).find(|a| a.id == "doc-log").unwrap_or_else(pdf_info)
            };
            s.open_doc_viewer_demo(MAIL.to_owned(), info, cx);
        }
        "attachments-docs" => s.open_message(MAIL.to_owned(), cx),
        "mbox-confirm" => s.ask_mbox_folder("inbox".into(), cx),
        "mbox-account-confirm" => {
            let id = s.active_id.clone();
            s.ask_mbox_account(id, cx)
        }
        "mbox-progress" => {
            s.mbox_job = Some(MboxJob::demo("Exporting Inbox to /home/you/Downloads/Inbox.mbox", 37, 120, 2));
        }
        // the newsletter with only a mailto to an other domain: the question shows it all
        "unsubscribe-mailto" => {
            let leave = mail::unsubscribe::parse(
                "<mailto:leave@lists.mailer-example.net?subject=Leave%20the%20list&body=Please%20remove%20me%20from%20this%20list.>",
                None,
            );
            if let Some(x) = s.invites.get_mut("demo-7") {
                x.unsubscribe = leave;
            }
            s.open_message("demo-7".to_owned(), cx);
            s.ask_unsubscribe("demo-7", cx);
        }
        // a real run of the demo inbox, into the temp folder
        "mbox-run" => s.demo_mbox_run(std::env::temp_dir().join("kopermail-demo-mbox"), cx),
        _ => return false,
    }
    cx.notify();
    true
}
