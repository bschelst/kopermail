// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The files of the original in a reply or forward, like outlook: a forward shows the
//! attachments of the original as files of the new mail (you can take one off), and
//! the pictures in the quote (cid:) come in so they are no grey boxes. A reply only
//! takes the pictures, outlook leaves the attachments of a reply off too.
//! First from the offline cache, else from the server. Before a forward on the web
//! route went without its files and you saw nothing of them.
//! What goes and what not is decided in `orig_plan`, a file that can not go is named
//! and Send asks before it goes without it.

use gpui::Context;
use mail::attachments::AttachmentInfo;
use mail::{Attachment, LinkAttachment};

use super::ComposeView;
use super::orig_plan::{
    Missing, Plan, left_out, log_plan, merge_missing, not_allowed, placed, plan, same_file, wanted,
};

/// What came of the files of the original
#[derive(Default)]
pub(crate) struct Fetched {
    pub(crate) got: Vec<Attachment>,
    /// cloud files of the original, they go as link
    pub(crate) links: Vec<LinkAttachment>,
    /// could not be fetched (or made), with the reason
    pub(crate) failed: Vec<Missing>,
    /// left out on purpose, never fetched (too big)
    pub(crate) left: Vec<Missing>,
    /// the error of the first download that failed, without the file name, so the
    /// outbox can tell a timeout from a "no"
    pub(crate) why: Option<String>,
    /// content keys of the .eml and .ics made of attached items, the server puts its
    /// own copy of those on a forward
    pub(crate) item_keys: Vec<u64>,
}

fn as_attachment(a: &AttachmentInfo, bytes: Vec<u8>) -> Attachment {
    Attachment {
        name: a.name.clone(),
        content_type: a.content_type.to_ascii_lowercase(),
        bytes,
        inline_id: a.content_id.clone().filter(|_| a.inline),
    }
}

/// The list of the original: the kept one, what the reader had in memory, else the
/// server. All three are the full list of the server (also the reader keeps the whole
/// list, not only its pictures). A empty kept list is no answer: it was kept before the
/// files were known, the forward came without any file and nothing in the log said why
async fn original_list(
    store: &std::sync::Mutex<store::Store>,
    handle: Option<&session::SessionHandle>,
    mid: &str,
    recent: Option<&Vec<AttachmentInfo>>,
) -> anyhow::Result<(Vec<AttachmentInfo>, &'static str)> {
    let list = mail::offline::cached_list(store, mid).unwrap_or_default();
    if !list.is_empty() {
        return Ok((list, "cache"));
    }
    if let Some(l) = recent.filter(|l| !l.is_empty()) {
        return Ok((l.clone(), "reader"));
    }
    match handle {
        Some(h) => Ok((mail::attachments::list(h, mid).await?, "server")),
        None => Ok((Vec::new(), "none")),
    }
}

/// The bytes of one file: the cache, the picture the reader had, else the server
async fn file_bytes(
    store: &std::sync::Mutex<store::Store>,
    handle: Option<&session::SessionHandle>,
    mid: &str,
    a: &AttachmentInfo,
    seen: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, String> {
    let kept = a
        .content_id
        .as_deref()
        .and_then(|cid| seen.iter().find(|(c, _)| c == cid))
        .map(|(_, b)| b.clone());
    let bytes = match mail::offline::cached_file(store, mid, &a.id).or(kept) {
        Some(b) => b,
        None => match handle {
            Some(h) => mail::attachments::download(h, mid, a).await.map_err(|e| format!("{e:#}"))?,
            None => return Err("offline".into()),
        },
    };
    if bytes.is_empty() {
        return Err("it came empty".into());
    }
    Ok(bytes)
}

/// A attached mail as .eml, a event as .ics when the server gives iCalendar
async fn item_file(
    handle: Option<&session::SessionHandle>,
    mid: &str,
    a: &AttachmentInfo,
) -> Result<Attachment, String> {
    let Some(h) = handle else {
        return Err("offline".into());
    };
    let mime = mail::attachments::item_mime(h, mid, a).await.map_err(|e| format!("{e:#}"))?;
    let (name, content_type) = mail::attachments::item_file_kind(&a.name, &mime);
    Ok(Attachment {
        name,
        content_type: content_type.into(),
        bytes: mime.into_bytes(),
        inline_id: None,
    })
}

/// The files of the original that go along with a reply or forward. Err only when the
/// list of the server failed, then nothing is known. `who` is for the log
pub(crate) async fn fetch_originals(
    store: &std::sync::Mutex<store::Store>,
    handle: Option<&session::SessionHandle>,
    mid: &str,
    files_too: bool,
    who: &str,
) -> anyhow::Result<Fetched> {
    // what the reader fetched of this mail just before, in memory
    let owner = store.lock().ok().and_then(|s| s.owner());
    let recent = owner.and_then(|o| mail::attachments::recall_pictures(&o, mid));
    let (list, from) = original_list(store, handle, mid, recent.as_ref().map(|r| &r.0)).await?;
    let mut seen = recent.map(|r| r.1).unwrap_or_default();
    // files that share one content id: which picture it was is not known, and one small
    // picture would be copied for every one of them
    seen.retain(|(cid, _)| list.iter().filter(|a| a.content_id.as_deref() == Some(cid)).count() == 1);
    let take = list.iter().filter(|a| wanted(a, files_too)).count();
    tracing::info!("{who}: the original has {} file(s) ({from}), {take} go along", list.len());
    let mut out = Fetched { left: left_out(&list, files_too), ..Fetched::default() };
    for a in &list {
        let p = plan(a, files_too);
        log_plan(who, a, &p);
        let one = match p {
            Plan::File => file_bytes(store, handle, mid, a, &seen).await.map(|b| as_attachment(a, b)),
            Plan::Item => {
                let made = item_file(handle, mid, a).await;
                if let Ok(f) = &made {
                    out.item_keys.push(f.content_key());
                }
                made
            }
            Plan::Link(url) => {
                match LinkAttachment::new(&url, &a.name) {
                    Ok(l) => out.links.push(l),
                    Err(e) => out.failed.push(Missing::new(&a.name, &format!("{e:#}"))),
                }
                continue;
            }
            Plan::Skip(_) => continue,
        };
        match one {
            Ok(file) => out.got.push(file),
            Err(e) => {
                tracing::warn!("{who}: {} of the original not fetched: {e}", a.name);
                out.failed.push(Missing::new(&a.name, &e));
                out.why.get_or_insert(e);
            }
        }
    }
    Ok(out)
}

/// the start of every outbox error about the files of the original. Such a error comes
/// before the send, the mail did not go out, so no look in Sent Items after it
pub(crate) const ORIGINALS_NOT_IN: &str = "the files of the original are not in yet";

/// The outbox, right before a send that went before the files were in: they are put
/// in the draft now. A picture taken out of the text stays out, a file that is there
/// already comes not twice. Err when one is missing, also a too big one: the mail may
/// not go without it, it comes back to the writer and the compose asks there. Only the
/// files the user said yes to (the note of the draft) may stay out
pub(crate) async fn add_originals(
    store: &std::sync::Mutex<store::Store>,
    handle: &session::SessionHandle,
    mut draft: mail::Draft,
) -> anyhow::Result<(mail::Draft, Vec<String>)> {
    let Some(o) = draft.originals.take() else {
        return Ok((draft, Vec::new()));
    };
    let f = fetch_originals(store, Some(handle), &o.message_id, o.files_too, "outbox")
        .await
        .map_err(|e| anyhow::anyhow!("{ORIGINALS_NOT_IN}: {e:#}"))?;
    let missing: Vec<Missing> = f.failed.into_iter().chain(f.left).collect();
    let stop = not_allowed(missing.clone(), &draft.missing_files, draft.missing_ok);
    if !stop.is_empty() {
        // no file names in the error: classify reads it, a name with "timeout" in it
        // would make a retry of a "no"
        let names: Vec<String> = stop.iter().map(Missing::label).collect();
        tracing::warn!("outbox: not taken from the original: {}", names.join(", "));
        let why = f.why.unwrap_or_else(|| "left out, open it to see which".into());
        anyhow::bail!("{ORIGINALS_NOT_IN}, {} file(s) missing: {why}", stop.len());
    }
    add_keys(&mut draft.item_copies, f.item_keys);
    add_keys(draft.file_copies.get_or_insert_default(), keys_of(&f.got));
    merge_originals(&mut draft, f.got, o.files_too);
    merge_links(&mut draft.links, f.links);
    // what the user said yes to: the notice after the send names them once more
    Ok((draft, missing.iter().map(Missing::label).collect()))
}

/// puts the fetched files in the draft: a picture only when the text shows it, else a
/// forward takes it as plain file (a reply not), never a file that is in there already
fn merge_originals(draft: &mut mail::Draft, got: Vec<Attachment>, files_too: bool) {
    let body = draft.body.clone();
    for a in got {
        if was_taken_off(&draft.taken_off, &a) {
            continue;
        }
        let a = placed(a, |cid| mail::text_has_cid(&body, cid));
        if a.inline_id.is_none() && !files_too {
            tracing::info!("outbox: {} is not in the text of the reply, it stays out", a.name);
            continue;
        }
        if !draft.attachments.iter().any(|b| same_file(b, &a)) {
            draft.attachments.push(a);
        }
    }
}

fn keys_of(files: &[Attachment]) -> Vec<u64> {
    files.iter().map(Attachment::content_key).collect()
}

/// the user removed this one before, a second fetch does not bring it back
fn was_taken_off(taken: &[mail::LocalFile], a: &Attachment) -> bool {
    let key = a.content_key();
    taken.iter().any(|t| t.key == key)
}

/// the keys of the item copies, each once: a second fetch adds no doubles
fn add_keys(keys: &mut Vec<u64>, got: Vec<u64>) {
    for k in got {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
}

/// the links of the original, each once
fn merge_links(links: &mut Vec<LinkAttachment>, got: Vec<LinkAttachment>) {
    for l in got {
        if !links.iter().any(|k| k.url == l.url) {
            links.push(l);
        }
    }
}

impl ComposeView {
    /// Start fetching: the whole list of the original from the cache, else the server.
    pub(super) fn fetch_original_files(
        &mut self,
        mid: String,
        files_too: bool,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            return;
        }
        let (store, handle) = (self.store.clone(), self.handle.clone());
        // a Send before they are in hands this to the outbox, that one gets them then
        self.originals_need = Some(mail::OriginalFiles { message_id: mid.clone(), files_too });
        // Send waits for these, see send_waits_for_uploads
        self.originals_coming(cx);
        let task = self.rt.spawn(async move {
            fetch_originals(&store, handle.as_ref(), &mid, files_too, "compose")
                .await
                .inspect_err(|e| {
                    tracing::warn!("compose: the files of the original are not listed: {e:#}")
                })
        });
        cx.spawn(async move |this, cx| {
            // a list that failed is no "nothing to take": Send asks before it goes
            let Ok(Ok(f)) = task.await else {
                let _ = this.update(cx, |v, cx| {
                    v.status = Some(
                        "The files of the original could not be fetched. Add them yourself if they must go along"
                            .into(),
                    );
                    if files_too {
                        let all = Missing::new("the files of the original mail", "the list could not be fetched");
                        merge_missing(&mut v.originals_missing, vec![all]);
                    }
                    v.originals_in(cx);
                });
                return;
            };
            let _ = this.update(cx, |v, cx| {
                v.take_original_files(f, files_too, cx);
                // one fetch per view: after this a picture with that cid is the users
                v.originals_body = None;
            });
        })
        .detach();
    }

    /// is `cid` shown in the text: the editor, or the text of a mail back from the outbox
    fn cid_in_text(&self, cx: &Context<Self>) -> impl Fn(&str) -> bool + use<> {
        let shown = self.editor.read(cx).picture_ids();
        let body = self.originals_body.clone();
        move |cid: &str| match &body {
            // the editor finds a picture only when the text writes the id the same
            Some(b) => mail::img_cid(b, cid).as_deref() == Some(cid),
            None => shown.iter().any(|s| s == cid),
        }
    }

    fn take_original_files(&mut self, f: Fetched, files_too: bool, cx: &mut Context<Self>) {
        let in_text = self.cid_in_text(cx);
        add_keys(&mut self.item_copies, f.item_keys);
        add_keys(self.file_copies.get_or_insert_default(), keys_of(&f.got));
        for a in f.got {
            if was_taken_off(&self.taken_off, &a) {
                tracing::info!("compose: {} was taken off before, it stays out", a.name);
                continue;
            }
            let a = placed(a, &in_text);
            if a.inline_id.is_none() && !files_too {
                // a reply takes no files, a picture the text does not show neither
                tracing::info!("compose: {} is not in the text of the reply, it stays out", a.name);
                continue;
            }
            // the same file the user put on himself, or a second answer: once only
            if self.attachments.iter().any(|b| same_file(b, &a)) {
                continue;
            }
            if let (Some(cid), Some(pic)) = (a.inline_id.clone(), super::picture_of(&a)) {
                self.editor.update(cx, |e, cx| {
                    e.add_picture(&cid, pic);
                    cx.notify();
                });
            }
            self.attachments.push(a);
        }
        merge_links(&mut self.links, f.links);
        let missing: Vec<Missing> = f.failed.into_iter().chain(f.left).collect();
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(Missing::label).collect();
            tracing::warn!("compose: not taken from the original: {}", names.join(", "));
            self.status = Some(format!(
                "Not taken from the original: {}. Add it yourself if it must go along",
                names.join(", ")
            ));
            merge_missing(&mut self.originals_missing, missing);
        }
        // after the files are in the list: a waiting Send takes them with it
        self.originals_in(cx);
    }
}

#[cfg(test)]
mod outbox_tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 1];

    fn file(name: &str, cid: Option<&str>) -> Attachment {
        Attachment {
            name: name.into(),
            bytes: PNG.to_vec(),
            inline_id: cid.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn originals_keep_pictures_of_the_text_and_files_already_there_once() {
        let mut d = mail::Draft {
            body: r#"<p>hi</p><img src="cid:keep">"#.into(),
            attachments: vec![file("report.pdf", None)],
            ..Default::default()
        };
        merge_originals(
            &mut d,
            vec![
                file("a.png", Some("keep")),
                file("b.png", Some("not-in-text")),
                file("report.pdf", None),
                file("other.pdf", None),
            ],
            true,
        );
        let got: Vec<_> = d.attachments.iter().map(|a| (a.name.as_str(), a.inline_id.as_deref())).collect();
        // a picture the text does not show goes now as plain file, before it was lost
        assert_eq!(
            got,
            [("report.pdf", None), ("a.png", Some("keep")), ("b.png", None), ("other.pdf", None)]
        );
    }

    #[test]
    fn a_reply_takes_only_the_pictures_of_the_text() {
        let mut d = mail::Draft { body: r#"<img src="cid:keep">"#.into(), ..Default::default() };
        merge_originals(&mut d, vec![file("a.png", Some("keep")), file("b.png", Some("gone"))], false);
        let names: Vec<_> = d.attachments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["a.png"]);
    }

    #[test]
    fn two_files_with_same_name_and_size_both_go() {
        let mut d = mail::Draft::default();
        let a = Attachment { name: "scan.pdf".into(), bytes: b"aaaa".to_vec(), ..Default::default() };
        let b = Attachment { bytes: b"bbbb".to_vec(), ..a.clone() };
        merge_originals(&mut d, vec![a.clone(), b, a], true);
        assert_eq!(d.attachments.len(), 2);
    }

    #[test]
    fn a_file_taken_off_before_does_not_come_back() {
        let gone = file("report.pdf", None);
        let taken = mail::LocalFile {
            name: gone.name.clone(),
            size: 5,
            key: gone.content_key(),
            kind: mail::CopyKind::File,
        };
        let mut d = mail::Draft { taken_off: vec![taken], ..Default::default() };
        merge_originals(&mut d, vec![gone, file("other.pdf", None)], true);
        let names: Vec<_> = d.attachments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["other.pdf"]);
    }

    #[test]
    fn a_picture_is_not_in_the_text_for_the_longer_id_of_a_other_one() {
        let mut d = mail::Draft { body: r#"<img src="cid:logo10">"#.into(), ..Default::default() };
        merge_originals(&mut d, vec![file("a.png", Some("logo1")), file("b.png", Some("logo10"))], true);
        let got: Vec<_> = d.attachments.iter().map(|a| a.inline_id.as_deref()).collect();
        assert_eq!(got, [None, Some("logo10")]);
    }

    #[test]
    fn item_keys_come_once() {
        let mut keys = vec![1, 2];
        add_keys(&mut keys, vec![2, 3, 3]);
        assert_eq!(keys, [1, 2, 3]);
    }

    #[test]
    fn links_come_once() {
        let l = LinkAttachment::new("https://x.sharepoint.com/a.docx", "a.docx").unwrap();
        let mut links = vec![l.clone()];
        merge_links(&mut links, vec![l.clone(), l]);
        assert_eq!(links.len(), 1);
    }

    #[test]
    fn a_text_picture_keeps_its_cid_a_file_not() {
        let info = |inline: bool, cid: &str| AttachmentInfo {
            id: "1".into(),
            name: "a.png".into(),
            content_type: "image/png".into(),
            size: 3,
            inline,
            is_item: false,
            content_id: Some(cid.into()),
            link: None,
        };
        assert_eq!(as_attachment(&info(true, "c1"), vec![1]).inline_id.as_deref(), Some("c1"));
        assert_eq!(as_attachment(&info(false, "c2"), vec![1]).inline_id, None);
    }

    #[test]
    fn an_old_outbox_row_without_the_note_still_loads() {
        let old = serde_json::to_value(mail::Draft::default()).unwrap();
        let mut obj = old.as_object().unwrap().clone();
        obj.remove("originals");
        let d: mail::Draft = serde_json::from_value(obj.into()).unwrap();
        assert!(d.originals.is_none());
    }
}
