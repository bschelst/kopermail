// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Work on a whole folder or many mails at once.

use lang::tr;
use super::*;

/// The same change on mails of one cache. Goes on after a mail that fails, the last
/// error comes back.
fn in_cache(
    cache: &std::sync::Mutex<store::Store>,
    ids: &[String],
    f: impl Fn(&mut store::Store, &str) -> store::Result<()>,
) -> store::Result<()> {
    let Ok(mut s) = cache.lock() else { return Ok(()) };
    ids.iter().fold(Ok(()), |last, id| f(&mut s, id).and(last))
}

/// What the user reads after a bulk action. The error itself is for the log only.
fn outcome(what: &str, done: usize, failed: usize, cut_off: bool) -> String {
    if cut_off && failed > 0 {
        tr!("{what}: {done} done and {failed} did not work, then it stopped. Try again for the rest", what = what, done = done, failed = failed)
    } else if cut_off {
        tr!("{what}: {done} done, then it stopped. Try again for the rest", what = what, done = done)
    } else if failed == 0 {
        tr!("{what}: {done} done", what = what, done = done)
    } else {
        tr!("{what}: {done} done, {failed} did not work. Try again", what = what, done = done, failed = failed)
    }
}

/// The mails for the last round in the cache. Removed ones all again: a sync that ran at the
/// same time can have put one back. Read marks only for what the watcher did not take yet, a
/// mail the user marked unread again meanwhile stays unread.
fn at_the_end(removes: bool, done: &[String], not_taken: Vec<String>) -> Vec<String> {
    if removes { done.to_vec() } else { not_taken }
}

impl Shell {
    pub(crate) fn run_bulk(
        &mut self,
        what: &'static str,
        folder: String,
        pick: Pick,
        action: BulkAction,
        cx: &mut Context<Self>,
    ) {
        self.run_bulk_on(self.active_id.clone(), what, folder, pick, action, cx);
    }

    /// The same in any account, also one that is not open.
    fn run_bulk_on(
        &mut self,
        account: String,
        what: &'static str,
        folder: String,
        pick: Pick,
        action: BulkAction,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            self.notice = Some(tr!("Demo mode: nothing changed on a server").into());
            return;
        }
        // the cache of this account, an other one can be open when it is done
        let Some(cache) = self.store_of(&account) else {
            self.notice = Some(tr!("This account is not in Kopermail anymore.").into());
            cx.notify();
            return;
        };
        let handle = self.handle_for(&account);
        // folder ids repeat over accounts, the spinner is only for the folders on screen
        let on_screen = account == self.active_id;
        let removes = !matches!(action, BulkAction::MarkRead);
        let marks_read = matches!(action, BulkAction::MarkRead);
        self.notice = Some(format!("{what}..."));
        let count_folder = folder.clone();
        if on_screen {
            self.bulk_busy.insert(folder.clone());
        }
        let progress = std::sync::Arc::new(mail::folders::BulkProgress::default());
        let counted = progress.clone();
        self.watch_bulk(&account, what, progress.clone(), count_folder.clone(), removes, cx);
        self.server_of(
            handle,
            what,
            move |h| async move {
                // the bulk lane: a sweep of thousands does not hold up sending or reading
                mail::folders::bulk_counted(&h.bulk(), &folder, &pick, &action, &counted).await
            },
            move |shell, r: BulkReport, cx| {
                if on_screen {
                    shell.bulk_busy.remove(&count_folder);
                }
                // the watcher stops at this: handled is set to the end
                progress
                    .handled
                    .store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
                // folder ids repeat too, the count is only for the account it ran in
                if std::sync::Arc::ptr_eq(&shell.store, &cache) {
                    shell.recount(count_folder, cx);
                } else {
                    // most mails of a big folder are not in the cache, only a sync knows how
                    // many are unread now
                    shell.resync_account(&account, cx);
                }
                let rest = at_the_end(removes, &r.done, progress.take_fresh());
                let kept = in_cache(&cache, &rest, |s, id| {
                    if removes {
                        s.remove_message(id)
                    } else if marks_read {
                        s.set_read(id, true)
                    } else {
                        Ok(())
                    }
                });
                if let Err(e) = kept {
                    tracing::warn!("{what}: cache: {e}");
                }
                if let Some(e) = &r.first_error {
                    tracing::warn!("{what}: {} failed, the first: {}", r.failed, crate::actions::log_safe(e));
                    tracing::debug!("{what}: the first error: {e}");
                }
                if removes || marks_read {
                    shell.bulk_done_on(&account, &rest, removes);
                }
                shell.notice = Some(outcome(what, r.done.len(), r.failed, r.cut_off));
                shell.refresh_lists(cx);
            },
            cx,
        );
    }

    /// The server did these: the found mails follow, and the number next to the account when
    /// an other one is open by now.
    fn bulk_done_on(&mut self, account: &str, ids: &[String], removes: bool) {
        if removes {
            self.hits_leave(account, ids);
            self.hits_done(account, ids);
        } else if self.search_results.is_some() {
            let read: Vec<_> = ids.iter().map(|id| Change::new(id, PendingOp::Read(true))).collect();
            self.hits_follow(account, &read);
        }
        self.recount_other(account);
    }

    /// "Empty folder: 300 of 1245" in the status bar while a bulk action runs, once a
    /// second, so a long one shows it is busy.
    fn watch_bulk(
        &mut self,
        account: &str,
        what: &'static str,
        progress: std::sync::Arc<mail::folders::BulkProgress>,
        folder: String,
        removes: bool,
        cx: &mut Context<Self>,
    ) {
        use std::sync::atomic::Ordering;
        let Some(cache) = self.store_of(account) else { return };
        let account = account.to_owned();
        let on_screen = account == self.active_id;
        cx.spawn(async move |this, cx| {
            // a run that failed never says it is done: stop when nothing moved for a while
            const STILL_TICKS: u32 = 300;
            let (mut still, mut last) = (0u32, 0usize);
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let handled = progress.handled.load(Ordering::Relaxed);
                let total = progress.total.load(Ordering::Relaxed);
                if handled == usize::MAX {
                    return;
                }
                still = if handled == last { still + 1 } else { 0 };
                last = handled;
                if still > STILL_TICKS {
                    let f = folder.clone();
                    let _ = this.update(cx, |s, cx| {
                        if on_screen {
                            s.bulk_busy.remove(&f);
                        }
                        cx.notify();
                    });
                    return;
                }
                let alive = this.update(cx, |s, cx| {
                    // what is done so far leaves the list (or turns read) and the count
                    // of the folder follows, not only at the end
                    let fresh = progress.take_fresh();
                    if !fresh.is_empty() {
                        // the unread ones among them lower the count right away, here in the
                        // cache; the server count comes once at the end (a request a second
                        // while microsoft throttles would only make it slower)
                        let unread_gone = cache
                            .lock()
                            .map(|st| {
                                fresh
                                    .iter()
                                    .filter(|id| {
                                        st.message(id).ok().flatten().is_some_and(|m| !m.is_read)
                                    })
                                    .count() as u32
                            })
                            .unwrap_or(0);
                        let kept = in_cache(&cache, &fresh, |st, id| {
                            if removes {
                                st.remove_message(id)
                            } else {
                                st.set_read(id, true)
                            }
                        });
                        if let Err(e) = kept {
                            tracing::warn!("bulk: cache: {e}");
                        }
                        // the folders on screen can be of an other account by now
                        if unread_gone > 0 && std::sync::Arc::ptr_eq(&s.store, &cache) {
                            let now = s
                                .folders
                                .iter()
                                .find(|f| f.id == folder)
                                .map_or(0, |f| f.unread);
                            let left = now.saturating_sub(unread_gone);
                            s.with_store(|st| st.set_unread(&folder, left));
                        }
                        s.bulk_done_on(&account, &fresh, removes);
                        s.refresh_lists(cx);
                    }
                    if total > 0 {
                        s.notice = Some(format!("{what}: {handled} of {total}"));
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn mark_folder_read(&mut self, folder: String, cx: &mut Context<Self>) {
        self.run_bulk(
            tr!("Mark all read"),
            folder,
            Pick::Unread,
            BulkAction::MarkRead,
            cx,
        );
    }

    /// Everything in the folder away for good. Meant for Deleted Items and Junk.
    pub fn empty_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        self.empty_folder_of(self.active_id.clone(), folder, cx);
    }

    /// The same for a folder of any account. The question names the account when it is
    /// not the open one.
    pub(crate) fn empty_folder_of(&mut self, account: String, folder: String, cx: &mut Context<Self>) {
        let text = if account == self.active_id {
            tr!("Every mail in it is deleted for good. This can not be undone.").to_owned()
        } else {
            tr!("Every mail in this folder of the account {account} is deleted for good. This can not be undone.",
                account = self.account_name_short(&account))
        };
        let name = self
            .folders_for_storage(&account)
            .iter()
            .find(|f| f.id == folder)
            .map_or_else(|| tr!("this folder").to_owned(), |f| format!("\"{}\"", f.name));
        self.ask(
            tr!("Empty {name}?", name = name),
            text,
            tr!("Empty folder"),
            true,
            move |s, cx| {
                s.run_bulk_on(
                    account,
                    tr!("Empty folder"),
                    folder,
                    Pick::All,
                    BulkAction::Delete { permanent: true },
                    cx,
                )
            },
            cx,
        );
    }

    /// Sweep: everything from the sender of the opened mail in this folder.
    pub fn sweep(&mut self, action: BulkAction, cx: &mut Context<Self>) {
        let (Some(folder), Some(sender)) = (
            self.selected_folder.clone(),
            self.selected()
                .map(|m| m.from_address.clone())
                .filter(|a| !a.is_empty()),
        ) else {
            self.notice = Some(tr!("Open a mail of the sender first").into());
            return;
        };
        // the account of the question, an other one can be open at the yes
        let account = self.active_id.clone();
        self.ask(
            tr!("Sweep this folder?"),
            tr!("Every mail from {sender} in this folder is handled at once.", sender = sender),
            tr!("Sweep"),
            true,
            move |s, cx| s.run_bulk_on(account, tr!("Sweep"), folder, Pick::From(sender), action, cx),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{at_the_end, outcome};

    #[test]
    fn mark_all_read_does_not_touch_a_mail_twice() {
        let progress = mail::folders::BulkProgress::default();
        let done = ["a".to_owned(), "b".to_owned()];
        progress.fresh.lock().unwrap().push("a".into());
        // the watcher takes this one, after it the user can mark it unread
        assert_eq!(progress.take_fresh(), ["a"]);
        progress.fresh.lock().unwrap().push("b".into());
        assert_eq!(at_the_end(false, &done, progress.take_fresh()), ["b"]);
        assert_eq!(at_the_end(true, &done, progress.take_fresh()), done);
    }

    #[test]
    fn a_bulk_action_ends_in_plain_words() {
        assert_eq!(outcome("Sweep", 12, 0, false), "Sweep: 12 done");
        assert!(outcome("Empty folder", 500, 0, true).starts_with("Empty folder: 500 done, then it stopped"));
        assert!(outcome("Empty folder", 498, 2, true).contains("2 did not work, then it stopped"));
        let some = outcome("Empty folder", 685, 1, false);
        assert_eq!(some, "Empty folder: 685 done, 1 did not work. Try again");
        // still a red line that stays
        assert!(crate::views::shell::is_problem(&some));
    }
}
