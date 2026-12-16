// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! New mail: the timer that looks for it and the notice of it.

use super::*;

/// The last desktop notification of new mail, to replace it in stead of adding one.
/// Only made on linux (the daemon gives the id), elsewhere every one is new.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub(crate) struct MailNote {
    pub(super) id: u32,
    pub(super) at: std::time::Instant,
    pub(super) count: usize,
    pub(super) lines: Vec<String>,
}

/// Characters that turn the reading direction, with them a name can look like an other one.
pub(crate) fn turns_text(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A name or subject for a notification: one line, the sender can't fake a second one.
pub(super) fn note_text(s: &str) -> String {
    s.chars()
        .filter(|&c| !turns_text(c))
        .map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .take(MAX_NOTE_TEXT)
        .collect()
}

/// Linux desktops read tags in the body, a subject must not make a link there.
pub(super) fn note_body(s: &str) -> String {
    if cfg!(all(unix, not(target_os = "macos"))) {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    } else {
        s.to_owned()
    }
}

impl Shell {
    /// Sync every few minutes and wake snoozed mail, as long as the session lives.
    pub(crate) fn start_sync_timer(&mut self, cx: &mut Context<Self>) {
        self.sync_timer = Some(cx.spawn(async move |this, cx| {
            let mut beat = crate::auto_sync::Beat::default();
            let mut mem = crate::mem_log::MemBeat::default();
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if mem.tick() {
                    crate::mem_log::log_memory("half hour");
                }
                let alive = this.update(cx, |shell, cx| {
                    shell.wake_snoozed(cx);
                    shell.reply_reminder_tick(cx);
                    // words added to the dictionary go into the settings
                    let learned = crate::spell::take_learned();
                    if !learned.is_empty() {
                        shell.update_settings(
                            move |s| {
                                for w in learned {
                                    if !s.mail.own_words.contains(&w) {
                                        s.mail.own_words.push(w);
                                    }
                                }
                            },
                            cx,
                        );
                    }
                    shell.bell_tick(cx);
                    shell.update_tick(cx);
                    shell.auto_sync_tick(&mut beat, cx);
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// Desktop notification for mail that came in with the last sync.
    pub(crate) fn notify_new_mail(&mut self, since: i64, cx: &mut Context<Self>) {
        let n = self.settings.notifications.clone();
        if (!n.enabled && !n.in_app && !n.invite_popups) || since == 0 {
            return;
        }
        let Some(inbox) = self.inbox_id.clone() else {
            return;
        };
        let new = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.unread_since(&inbox, since, 20).ok())
            .unwrap_or_default();
        let me = self.active_id.clone();
        let new = self.not_yet_announced(&me, new);
        // an other account can have had news with the same id
        for m in &new {
            self.news_owner.remove(&m.id);
        }
        if self.mail_may_notify(&self.active_id) {
            self.announce_mail(&new, None, cx);
            self.invite_popups_for(&new, &me, cx);
        }
    }

    /// Only the mails not told before; they count as told from now on. Kept small: a
    /// mail older than the last few hundred is not new any more anyway.
    pub(crate) fn not_yet_announced(
        &mut self,
        account: &str,
        new: Vec<outlook_core::MessageSummary>,
    ) -> Vec<outlook_core::MessageSummary> {
        const KEEP: usize = 500;
        if self.announced.len() > KEEP {
            self.announced.clear();
        }
        new.into_iter().filter(|m| self.announced.insert(format!("{account} {}", m.id))).collect()
    }

    /// Bell, cards and the desktop notification for new mail. `account` is set for mail
    /// of an account that is not the active one, it goes in front of the title.
    pub(crate) fn announce_mail(
        &mut self,
        new: &[outlook_core::MessageSummary],
        account: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let n = self.settings.notifications.clone();
        if new.is_empty() || (!n.enabled && !n.in_app) {
            return;
        }
        self.bell_mail(new, cx);
        // the desktop notification is a setting of its own
        if !n.enabled {
            return;
        }
        // shortly after the last one: that one is replaced with the count of both, so a
        // few syncs (or accounts) after another give one popup, not a pile of them
        let lines: Vec<String> = new
            .iter()
            .map(|m| format!("{}: {}", note_text(&m.from), note_text(&m.subject)))
            .collect();
        let merge = self
            .mail_note
            .as_ref()
            .filter(|m| m.at.elapsed() < NOTE_MERGE)
            .map(|m| (m.id, m.count, m.lines.clone()));
        // the mails of the one it replaces stay behind its buttons
        let mut mails: Vec<(String, String)> = new
            .iter()
            .map(|m| (self.owner_of(&m.id).unwrap_or_else(|| self.active_id.clone()), m.id.clone()))
            .collect();
        if let Some(old) = merge.as_ref().and_then(|(id, ..)| self.note_mails.get(id)) {
            mails.extend(old.mails.iter().cloned());
        }
        let (replace, count, lines) = match merge {
            Some((id, count, old)) => (
                Some(id),
                count + new.len(),
                lines.into_iter().chain(old).take(3).collect::<Vec<_>>(),
            ),
            None => (None, new.len(), lines.into_iter().take(3).collect()),
        };
        let (summary, body) = if !n.show_preview {
            (format!("{count} new mail"), String::new())
        } else if count == 1 {
            (note_text(&new[0].from), note_text(&new[0].subject))
        } else {
            (format!("{count} new mails"), lines.join("\n"))
        };
        // the account only when it is about this one batch
        let summary = match account.filter(|_| replace.is_none()) {
            Some(a) => format!("{a}: {summary}"),
            None => summary,
        };
        // locked: who wrote and about what stays off the desktop
        let (summary, body) = if self.lock.locked {
            ("New mail".to_owned(), String::new())
        } else {
            (summary, body)
        };
        let mut note = notify_rust::Notification::new();
        crate::note_icon::apply(&mut note);
        note.appname(settings::DISPLAY_NAME)
            .summary(&summary)
            .body(&note_body(&body));
        if let Some(id) = replace {
            note.id(id);
        }
        if n.sound {
            note.sound_name(::settings::sound_for_os(&n.sound_name));
        }
        // linux over our own bus code: there the click is checked on who sends it
        #[cfg(target_os = "linux")]
        {
            let list = crate::note_buttons::buttons(count, self.lock.locked);
            // only when we know all the mails it is about
            if !list.is_empty() && mails.len() == count && crate::note_buttons::room_for_buttons() {
                let body = note_body(&body);
                let text = crate::note_bus::NoteText {
                    app: settings::DISPLAY_NAME,
                    summary: &summary,
                    body: &body,
                    replace,
                    sound: n.sound.then_some(n.sound_name.as_str()),
                };
                // over our own bus code, there the click is checked on who sends it
                match crate::note_bus::show(&text, list) {
                    Ok(shown) => {
                        self.mail_note = Some(MailNote {
                            id: shown.id,
                            at: std::time::Instant::now(),
                            count,
                            lines,
                        });
                        let id = shown.id;
                        self.watch_note(id, move || shown.wait(), mails, cx);
                        return;
                    }
                    // then it comes without buttons
                    Err(e) => tracing::debug!("notification with buttons: {e}"),
                }
            }
        }
        // windows and macOS: the buttons through notify-rust, the answer on a thread
        #[cfg(not(target_os = "linux"))]
        {
            let list = crate::note_buttons::buttons(count, self.lock.locked);
            if !list.is_empty() && mails.len() == count && crate::note_buttons::room_for_buttons() {
                if let Some(wait) = crate::note_buttons::show_with_buttons(&mut note, list) {
                    let id = crate::note_buttons::next_note_id();
                    self.watch_note(id, wait, mails, cx);
                    return;
                }
            }
        }
        // a missing notification daemon is no reason to bother the user
        match note.show() {
            Ok(_handle) => {
                // only the freedesktop daemon gives an id to replace later
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    self.mail_note = Some(MailNote {
                        id: _handle.id(),
                        at: std::time::Instant::now(),
                        count,
                        lines,
                    });
                    self.note_mails.remove(&_handle.id());
                }
            }
            Err(e) => tracing::debug!("notification: {e}"),
        }
    }
}

#[cfg(test)]
mod note_tests {
    use super::{note_body, note_text};

    #[test]
    fn a_sender_can_not_fake_a_notification() {
        assert_eq!(note_text("Ann\nYour bank\u{202e}x"), "Ann Your bankx");
        assert_eq!(note_text(&"é".repeat(500)).chars().count(), 200);
        #[cfg(target_os = "linux")]
        assert_eq!(note_body("<a href='x'>R&D</a>"), "&lt;a href='x'&gt;R&amp;D&lt;/a&gt;");
        let _ = note_body("");
    }
}
