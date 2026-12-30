// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Available offline": a folder kept whole in the cache. All its mails (also the old
//! ones), every text, the pictures in the text and the attachments up to a size. It
//! runs over the session it is given (the app gives the bulk lane), one mail at a time.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use anyhow::{Result, anyhow};
use base64::Engine as _;
use store::Store;

use crate::api::MailApi;
use crate::attachments::{self, AttachmentInfo};
use crate::parse::parse_messages;
use crate::sync::{list_json, messages_path};

/// mails per list page
const PAGE: u32 = 200;
/// pages in one run at most (100 000 mails)
const MAX_PAGES: u32 = 500;
/// mails that get their text in one round, then the progress is counted again
const ROUND: u32 = 25;

/// How far a folder is, read by the ui while it fills.
#[derive(Debug, Default)]
pub struct OfflineProgress {
    /// mails of the folder on the server (or in the cache when that is more)
    pub total: AtomicU64,
    /// mails that are whole
    pub ready: AtomicU64,
    /// what the folder takes in the cache, texts and files
    pub bytes: AtomicU64,
    pub running: AtomicBool,
    /// set by the ui: stop after the mail that is busy now
    pub stop: AtomicBool,
    /// why the last fill stopped early, shown on the folder (None: no problem)
    pub error: Mutex<Option<String>>,
}

impl OfflineProgress {
    pub fn get(&self) -> (u64, u64) {
        (self.ready.load(Relaxed), self.total.load(Relaxed))
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Relaxed)
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }

    pub fn set_error(&self, error: Option<String>) {
        if let Ok(mut e) = self.error.lock() {
            *e = error;
        }
    }

    /// The counts of the cache, without the server. `server_total` 0: not known.
    pub fn count(&self, store: &Mutex<Store>, folder_id: &str, server_total: u64) -> Result<()> {
        let c = lock(store)?.offline_count(folder_id)?;
        self.ready.store(c.ready, Relaxed);
        self.bytes.store(c.bytes, Relaxed);
        self.total
            .store(server_total.max(c.messages).max(self.total.load(Relaxed)), Relaxed);
        Ok(())
    }
}

/// A file attachment that is kept: a real file (no link, no attached item) not over
/// the cap. A big one comes only when asked (save, open), not in the background fill
pub fn wants_file(info: &AttachmentInfo, cap: u64) -> bool {
    !info.inline
        && info.content_id.is_none()
        && info.link.is_none()
        && !info.is_item
        && info.size <= cap.min(attachments::ONE_GO_BYTES)
}

/// A picture of the text: it has a cid and could be a picture.
pub fn wants_inline(info: &AttachmentInfo) -> bool {
    let t = info.content_type.to_ascii_lowercase();
    info.content_id.is_some()
        && info.link.is_none()
        && !info.is_item
        && info.size <= attachments::ONE_GO_BYTES
        && (t.starts_with("image/") || t.is_empty() || t.starts_with("application/octet-stream"))
}

fn lock(store: &Mutex<Store>) -> Result<std::sync::MutexGuard<'_, Store>> {
    store
        .lock()
        .map_err(|_| anyhow!("mail cache is unavailable"))
}

/// The attachment list kept for a mail, None when there is none.
pub fn cached_list(store: &Mutex<Store>, message_id: &str) -> Option<Vec<AttachmentInfo>> {
    let text = store.lock().ok()?.att_list(message_id).ok()??;
    serde_json::from_str(&text).ok()
}

/// The bytes of a kept attachment.
pub fn cached_file(store: &Mutex<Store>, message_id: &str, att_id: &str) -> Option<Vec<u8>> {
    store.lock().ok()?.att_file(message_id, att_id).ok()?
}

/// The kept pictures of the text as (cid, data url), None when the mail has no kept
/// list (then they come from the server). The bool: no picture of the list is missing,
/// a fill that was stopped halfway has the list but not all files.
pub fn cached_inline(store: &Mutex<Store>, message_id: &str) -> Option<(Vec<(String, String)>, bool)> {
    let list = cached_list(store, message_id)?;
    let st = store.lock().ok()?;
    let mut out = Vec::new();
    let mut all = true;
    for a in list.iter().filter(|a| a.content_id.is_some()) {
        let Some(bytes) = st.att_file(message_id, &a.id).ok().flatten() else {
            // the fill never asks a pdf with a cid or a giant one, those are not missing
            all &= !wants_inline(a);
            continue;
        };
        let (Some(cid), Some(ct)) = (a.content_id.clone(), attachments::image_type(&bytes)) else {
            continue;
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        out.push((cid, format!("data:{ct};base64,{b64}")));
    }
    Some((out, all))
}

/// One page of the mails of a folder, into the cache. Gives the ids and how many of
/// them the cache had already.
async fn list_page(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
    skip: u32,
) -> Result<(usize, usize)> {
    let path = format!("{}&$skip={skip}", messages_path(folder_id, PAGE));
    let since = lock(store)?.removals_so_far();
    let body = list_json(api, &path).await?;
    let msgs = parse_messages(&body, folder_id)?;
    let ids: Vec<String> = msgs.iter().map(|m| m.id.clone()).collect();
    let mut st = lock(store)?;
    let known = st.known_ids(&ids)?;
    st.upsert_page(&msgs, since)?;
    Ok((msgs.len(), known))
}

/// tries of one page before the fill gives up
const PAGE_TRIES: u32 = 3;
/// how fast a pause between two tries sees that the fill was stopped
const STOP_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// A page that fails once (the hidden browser of the account went to a other page
/// just then, a short network hick) gets two more tries with a pause, before one
/// such moment stops the whole fill. Without session it gives up at once, None when
/// the fill was stopped during a pause
async fn list_page_again(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
    skip: u32,
    p: &OfflineProgress,
) -> Result<Option<(usize, usize)>> {
    let mut pause = std::time::Duration::from_secs(3);
    let mut tried = 1;
    loop {
        match list_page(api, store, folder_id, skip).await {
            Ok(page) => return Ok(Some(page)),
            Err(e)
                if tried < PAGE_TRIES
                    && !p.stop.load(Relaxed)
                    && !format!("{e:#}").contains("session is not running") =>
            {
                tracing::debug!("offline list page {skip} failed, again in {pause:?}: {e:#}");
                // the pause in small steps: turned off in the mean time, nothing
                // more goes in the cache after its clean up
                let until = std::time::Instant::now() + pause;
                while std::time::Instant::now() < until {
                    if p.stop.load(Relaxed) {
                        return Ok(None);
                    }
                    tokio::time::sleep(STOP_POLL).await;
                }
                if p.stop.load(Relaxed) {
                    return Ok(None);
                }
                pause *= 2;
                tried += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Everything the folder has on the server into the cache. Stops at a page that was
/// all known once the cache has as many as the server, so a later run only reads the
/// newest page.
async fn list_all(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
    server_total: u64,
    p: &OfflineProgress,
) -> Result<()> {
    for page in 0..MAX_PAGES {
        if p.stop.load(Relaxed) {
            return Ok(());
        }
        // None: stopped during a pause, the folder is not whole so no filled mark
        let Some((n, known)) = list_page_again(api, store, folder_id, page * PAGE, p).await? else {
            return Ok(());
        };
        let cached = lock(store)?.offline_count(folder_id)?.messages;
        p.total.store(server_total.max(cached), Relaxed);
        if n < PAGE as usize || (known == n && cached >= server_total) {
            // the whole folder is here, no hole after "Oldest on top" any more
            lock(store)?.filled_down_to(folder_id, i64::MIN)?;
            break;
        }
    }
    Ok(())
}

/// One mail whole: its text, then its pictures and files, the list last (the list is
/// what makes it count as ready).
pub async fn keep_mail(
    api: &impl MailApi,
    store: &Mutex<Store>,
    message_id: &str,
    cap: u64,
) -> Result<()> {
    let cached = lock(store)?.body(message_id)?;
    let body = match cached {
        Some(b) => b,
        None => {
            let b = crate::fetch_body(api, message_id).await?;
            lock(store)?.put_body(&b)?;
            b
        }
    };
    let has_files = lock(store)?
        .message(message_id)?
        .is_some_and(|m| m.has_attachments);
    let cid = body
        .html
        .as_deref()
        .is_some_and(|h| h.to_ascii_lowercase().contains("cid:"));
    if !has_files && !cid {
        return Ok(());
    }
    let list = attachments::list(api, message_id).await?;
    for a in &list {
        if !(wants_inline(a) || wants_file(a, cap)) {
            continue;
        }
        if lock(store)?.has_att_file(message_id, &a.id)? {
            continue;
        }
        match attachments::download(api, message_id, a).await {
            Ok(bytes) => lock(store)?.put_att_file(message_id, &a.id, &bytes)?,
            // one file that fails does not hold up the mail, it opens from the server
            Err(e) => tracing::debug!("offline file skipped: {e:#}"),
        }
    }
    let text = serde_json::to_string(&list)?;
    lock(store)?.put_att_list(message_id, &text)?;
    Ok(())
}

/// Fill one folder. `server_total` is the count the server gave for it.
pub async fn fill_folder(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
    server_total: u64,
    cap: u64,
    p: &OfflineProgress,
) -> Result<()> {
    p.count(store, folder_id, server_total)?;
    list_all(api, store, folder_id, server_total, p).await?;
    let mut failed: std::collections::HashSet<String> = Default::default();
    loop {
        if p.stop.load(Relaxed) {
            break;
        }
        let todo: Vec<String> = lock(store)?
            .offline_todo(folder_id, ROUND + failed.len() as u32)?
            .into_iter()
            .filter(|id| !failed.contains(id))
            .take(ROUND as usize)
            .collect();
        if todo.is_empty() {
            break;
        }
        for id in todo {
            if p.stop.load(Relaxed) {
                break;
            }
            if let Err(e) = keep_mail(api, store, &id, cap).await {
                if format!("{e:#}").contains("session is not running") {
                    return Err(e);
                }
                tracing::debug!("offline mail skipped: {e:#}");
                failed.insert(id);
            }
        }
        p.count(store, folder_id, 0)?;
    }
    p.count(store, folder_id, 0)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(size: u64) -> AttachmentInfo {
        AttachmentInfo {
            id: "a".into(),
            name: "x.pdf".into(),
            content_type: "application/pdf".into(),
            size,
            inline: false,
            is_item: false,
            content_id: None,
            link: None,
        }
    }

    /// Deletes a mail while the page is on its way, the answer has it still.
    struct DeletesMeanwhile<'a>(&'a Mutex<Store>);

    impl MailApi for DeletesMeanwhile<'_> {
        async fn get_json(&self, _: &str) -> Result<serde_json::Value> {
            self.0.lock().unwrap().remove_message("a")?;
            Ok(serde_json::json!({"value": [{"Id": "a", "Subject": "a"}, {"Id": "b", "Subject": "b"}]}))
        }
    }

    #[test]
    fn a_mail_deleted_during_the_fill_stays_away() {
        let store = Mutex::new(Store::open_in_memory().unwrap());
        let mail = outlook_core::MessageSummary { id: "a".into(), folder_id: "f".into(), ..Default::default() };
        store.lock().unwrap().upsert_messages(&[mail]).unwrap();
        crate::actions::tests::block_on(list_page(&DeletesMeanwhile(&store), &store, "f", 0)).unwrap();
        assert_eq!(store.lock().unwrap().message_ids("f").unwrap(), ["b"]);
    }

    #[test]
    fn files_under_the_cap_are_kept() {
        let mb = 1024 * 1024;
        assert!(wants_file(&info(2 * mb), 10 * mb));
        assert!(!wants_file(&info(11 * mb), 10 * mb));
        // the api hands no more than this, a bigger cap does not change that
        assert!(!wants_file(&info(attachments::ONE_GO_BYTES + 1), 100 * mb));
        assert!(!wants_file(&info(10), 0));
    }

    #[test]
    fn links_items_and_inline_parts_are_no_files() {
        let mb = 1024 * 1024;
        let link = AttachmentInfo {
            link: Some("https://x".into()),
            ..info(1)
        };
        let item = AttachmentInfo {
            is_item: true,
            ..info(1)
        };
        let pic = AttachmentInfo {
            content_id: Some("c1".into()),
            content_type: "image/png".into(),
            inline: true,
            ..info(1)
        };
        assert!(!wants_file(&link, mb));
        assert!(!wants_file(&item, mb));
        assert!(!wants_file(&pic, mb));
        assert!(wants_inline(&pic));
        assert!(!wants_inline(&info(1)));
        let pdf_with_cid = AttachmentInfo {
            content_id: Some("c2".into()),
            ..info(1)
        };
        assert!(!wants_inline(&pdf_with_cid));
    }

    #[test]
    fn kept_list_and_pictures_come_back() {
        let store = Mutex::new(Store::open_in_memory().unwrap());
        let pic = AttachmentInfo {
            id: "p1".into(),
            content_id: Some("logo".into()),
            content_type: "image/png".into(),
            inline: true,
            ..info(4)
        };
        let list = vec![pic, info(3)];
        {
            let mut s = store.lock().unwrap();
            s.put_att_list("m1", &serde_json::to_string(&list).unwrap())
                .unwrap();
            s.put_att_file("m1", "p1", &[0x89, b'P', b'N', b'G', 0, 0])
                .unwrap();
        }
        assert_eq!(cached_list(&store, "m1").unwrap().len(), 2);
        let (inline, all) = cached_inline(&store, "m1").unwrap();
        assert!(all);
        assert_eq!(inline.len(), 1);
        assert_eq!(inline[0].0, "logo");
        assert!(inline[0].1.starts_with("data:image/png;base64,"));
        assert!(cached_inline(&store, "other").is_none());
        // a fill stopped halfway: the list is there, the second picture not
        let second = AttachmentInfo { id: "p2".into(), content_id: Some("two".into()), ..list[0].clone() };
        let more = vec![list[0].clone(), second];
        store.lock().unwrap().put_att_list("m1", &serde_json::to_string(&more).unwrap()).unwrap();
        let (some, all) = cached_inline(&store, "m1").unwrap();
        assert_eq!((some.len(), all), (1, false));
        assert!(cached_file(&store, "m1", "p1").is_some());
        // a pdf with a cid is never kept, so it is not missing either
        let pdf = AttachmentInfo { id: "p3".into(), content_id: Some("doc".into()), ..info(5) };
        let with_pdf = vec![list[0].clone(), pdf];
        store.lock().unwrap().put_att_list("m1", &serde_json::to_string(&with_pdf).unwrap()).unwrap();
        assert!(cached_inline(&store, "m1").unwrap().1);
    }
}
