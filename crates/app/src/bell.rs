// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The bell at the top right, like outlook: new mail and meeting reminders of this
//! session, newest first. Meetings get a reminder before they start, see Settings > Notifications.

use lang::tr;
use std::collections::{HashMap, VecDeque};

use gpui::Context;
use outlook_core::MessageSummary;

use crate::state::Shell;

pub(crate) const MAX_ITEMS: usize = 50;
/// how often the next hour of the calendar is asked
const LOOK_AHEAD_EVERY_MINS: u32 = 5;

#[derive(Debug, Clone, PartialEq)]
pub enum BellTarget {
    Mail(String),
    Event(String),
    /// a refused mail in the outbox of this account: a click opens it again to fix
    Outbox(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct BellItem {
    pub when: i64,
    pub title: String,
    pub text: String,
    pub target: BellTarget,
    /// a mail in which I am @mentioned: an @ on its card, the Mentions filter
    pub mention: bool,
    /// the sender, for the photo on the card
    pub from_address: Option<String>,
}

/// a card in the window, it goes away by itself after this long
const MAX_TOASTS: usize = 3;

#[derive(Default)]
pub struct Bell {
    /// the cards on screen now, newest first
    pub toasts: Vec<(u64, BellItem, Option<String>)>,
    next_toast: u64,
    pub items: VecDeque<BellItem>,
    /// not looked at yet, the dot on the bell
    pub unseen: usize,
    /// per event: how often its reminder showed, answered or not (bounded, see remind)
    reminders: HashMap<String, crate::remind::State>,
    /// the events of the coming hour, asked every few minutes
    upcoming: Vec<mail::calendar::Event>,
    minutes: u32,
}

impl Bell {
    /// The coming meeting with this id.
    pub(crate) fn coming(&self, id: &str) -> Option<&mail::calendar::Event> {
        self.upcoming.iter().find(|e| e.id == id)
    }

    pub fn push(&mut self, item: BellItem) {
        self.items.push_front(item);
        self.items.truncate(MAX_ITEMS);
        self.unseen = (self.unseen + 1).min(MAX_ITEMS);
    }
}

impl Shell {
    /// New mail into the bell, called with what the desktop notification shows.
    pub(crate) fn bell_mail(&mut self, new: &[MessageSummary], cx: &mut Context<Self>) {
        let now = chrono::Utc::now().timestamp();
        for m in new.iter().take(10).rev() {
            self.bell.push(BellItem {
                when: now,
                title: m.from.clone(),
                text: m.subject.clone(),
                target: BellTarget::Mail(m.id.clone()),
                mention: m.mentioned,
                from_address: Some(m.from_address.clone()).filter(|a| !a.is_empty()),
            });
        }
        // a card in the window for the newest ones, the preview only when that is on
        let preview = self.settings.notifications.show_preview;
        for m in new.iter().take(MAX_TOASTS).rev() {
            let item = BellItem {
                when: now,
                title: m.from.clone(),
                text: if preview {
                    m.subject.clone()
                } else {
                    tr!("New mail").into()
                },
                target: BellTarget::Mail(m.id.clone()),
                mention: m.mentioned,
                from_address: None,
            };
            // one line of text: the empty lines of the mail made the card very high
            let extra = preview.then(|| one_line(&m.preview, 120));
            self.toast(item, extra, Some(m.from_address.clone()), cx);
        }
    }

    /// Show a card in the window, when that is on. It goes after a few seconds.
    pub(crate) fn toast(
        &mut self,
        item: BellItem,
        extra: Option<String>,
        _photo_of: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.settings.notifications.in_app {
            return;
        }
        self.bell.next_toast += 1;
        let id = self.bell.next_toast;
        self.bell.toasts.insert(0, (id, item, extra));
        self.bell.toasts.truncate(MAX_TOASTS);
        if let Some(stay) = self.popup_stay() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(stay).await;
                let _ = this.update(cx, |s, cx| {
                    s.bell.toasts.retain(|(t, _, _)| *t != id);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// How long a popup stays (the setting), None: until it is closed.
    pub(crate) fn popup_stay(&self) -> Option<std::time::Duration> {
        let secs = self.settings.notifications.popup_secs;
        (secs > 0).then(|| std::time::Duration::from_secs(u64::from(secs)))
    }

    /// Every minute: ask the coming hour now and then, remind what starts soon.
    pub(crate) fn bell_tick(&mut self, cx: &mut Context<Self>) {
        self.bell.minutes += 1;
        if self.handle.is_some()
            && (self.bell.minutes == 1 || self.bell.minutes.is_multiple_of(LOOK_AHEAD_EVERY_MINS))
        {
            let now = chrono::Utc::now().timestamp();
            let Some(h) = self.handle.clone() else {
                return;
            };
            // every calendar that is on in the open account, and the calendar of every
            // other signed in account (not the shared mailboxes, they are an account's)
            let ids: Vec<Option<String>> = if self.cal.calendars.is_empty() {
                vec![None]
            } else {
                self.cal
                    .calendars
                    .iter()
                    .filter(|c| !self.cal.hidden.contains(&c.id))
                    .map(|c| Some(c.id.clone()))
                    .collect()
            };
            let others: Vec<(String, session::SessionHandle)> = self
                .others
                .iter()
                .filter(|o| !matches!(o.kind, settings::AccountKind::Shared { .. }))
                .filter(|o| matches!(o.session, outlook_core::SessionState::Ready { .. }))
                .filter_map(|o| o.handle.clone().map(|h| (o.id.clone(), h)))
                .collect();
            let task = self.rt.spawn(async move {
                // 36 hours: the reminders, and the next meeting above the ribbon
                let (from, to) = (now - 3600, now + 36 * 3600);
                let mut all = Vec::new();
                for id in ids {
                    match mail::calendar::calendar_view(&h, from, to, id.as_deref()).await {
                        Ok(list) => all.extend(list),
                        Err(e) => tracing::debug!("coming meetings of a calendar: {e:#}"),
                    }
                }
                for (acct, h2) in others {
                    let got = tokio::time::timeout(
                        crate::calendar::OTHER_ACCOUNT_WAIT,
                        mail::calendar::calendar_view(&h2, from, to, None),
                    )
                    .await;
                    match got {
                        Ok(Ok(list)) => all.extend(list.into_iter().map(|mut e| {
                            e.calendar_id = format!("acct:{acct}");
                            e
                        })),
                        Ok(Err(e)) => tracing::debug!("coming meetings of {acct}: {e:#}"),
                        Err(_) => tracing::debug!("coming meetings of {acct}: too slow"),
                    }
                }
                // the same meeting in two calendars counts once
                all.sort_by_key(|e| e.start);
                let mut seen = std::collections::HashSet::new();
                all.retain(|e| seen.insert((e.subject.clone(), e.start)));
                all
            });
            cx.spawn(async move |this, cx| {
                if let Ok(list) = task.await {
                    let _ = this.update(cx, |s, _| s.bell.upcoming = list);
                }
            })
            .detach();
        }
        self.remind_due(cx);
    }

    /// The meeting reminders that are due now: the first one, a repeat or a snooze
    /// that ran out. Muted accounts and quiet hours get none, that counts as answered.
    fn remind_due(&mut self, cx: &mut Context<Self>) {
        use crate::remind;
        let now = chrono::Utc::now().timestamp();
        let n = self.settings.notifications.clone();
        if !n.meeting_reminders {
            return;
        }
        let rules = remind::Rules::from_settings(&n);
        let due: Vec<mail::calendar::Event> =
            remind::due(&self.bell.upcoming, &self.bell.reminders, now, rules)
                .into_iter()
                .cloned()
                .collect();
        for e in due {
            let old = self.bell.reminders.get(&e.id).copied();
            let account = remind::account_of(&e, &self.active_id).to_owned();
            if self.settings.general.is_muted(&account, now) {
                let st = remind::acknowledged(old.as_ref(), e.start, now);
                self.bell.reminders.insert(e.id.clone(), st);
                continue;
            }
            let first = old.is_none_or(|o| o.start != e.start);
            self.bell
                .reminders
                .insert(e.id.clone(), remind::shown(old.as_ref(), e.start, now));
            self.show_reminder(&e, now, first, &n, cx);
        }
        let states = std::mem::take(&mut self.bell.reminders);
        self.bell.reminders = remind::pruned(states, now);
    }

    /// One reminder on screen: in the bell (first time only), a card, the desktop.
    fn show_reminder(
        &mut self,
        e: &mail::calendar::Event,
        now: i64,
        first: bool,
        n: &settings::Notifications,
        cx: &mut Context<Self>,
    ) {
        let when = crate::remind::when_text(e.start, now);
        let text = if e.location.is_empty() {
            when
        } else {
            format!("{when}, {}", e.location)
        };
        let item = BellItem {
            when: now,
            title: e.subject.clone(),
            text: text.clone(),
            target: BellTarget::Event(e.id.clone()),
            mention: false,
            from_address: None,
        };
        if first {
            self.bell.push(item.clone());
        }
        // a repeat replaces the card that is still there
        self.bell
            .toasts
            .retain(|(_, it, _)| it.target != BellTarget::Event(e.id.clone()));
        self.toast(item, None, None, cx);
        if n.enabled {
            let mut note = notify_rust::Notification::new();
            crate::note_icon::apply(&mut note);
            // locked: no subject on the desktop either
            let (summary, body) = if self.lock.locked {
                (tr!("Reminder").to_owned(), String::new())
            } else {
                (e.subject.clone(), text)
            };
            note.appname(settings::DISPLAY_NAME)
                .summary(&summary)
                .body(&body);
            if n.sound {
                note.sound_name(::settings::sound_for_os(&n.sound_name));
            }
            if let Err(err) = note.show() {
                tracing::debug!("reminder: {err}");
            }
        }
        cx.notify();
    }

    /// The start of a meeting the bell knows, for the reminder state.
    fn reminder_start(&self, id: &str) -> Option<i64> {
        self.bell.reminders.get(id).map(|s| s.start).or_else(|| {
            self.bell
                .upcoming
                .iter()
                .find(|e| e.id == id)
                .map(|e| e.start)
        })
    }

    /// Closed (x), opened or joined: the reminder of this meeting does not come back.
    pub(crate) fn reminder_ack(&mut self, id: &str) {
        let Some(start) = self.reminder_start(id) else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let st = crate::remind::acknowledged(self.bell.reminders.get(id), start, now);
        self.bell.reminders.insert(id.to_owned(), st);
    }

    /// Snooze: once more in a few minutes, no repeats before that.
    pub(crate) fn reminder_snooze(&mut self, id: &str) {
        let Some(start) = self.reminder_start(id) else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let st = crate::remind::snoozed(self.bell.reminders.get(id), start, now);
        self.bell.reminders.insert(id.to_owned(), st);
    }

    /// the meeting link of an event, when it has one
    fn join_url(&self, id: &str) -> Option<String> {
        self.bell
            .upcoming
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.online_meeting_url.clone())
    }

    /// A click on a bell item: the mail, or the calendar with the event open.
    pub fn bell_open(&mut self, target: BellTarget, cx: &mut Context<Self>) {
        match target {
            // a reply reminder whose mail is not in the cache: nothing to open
            BellTarget::Mail(id) if id.is_empty() => self.view = crate::state::View::Mail,
            BellTarget::Mail(id) => {
                self.view = crate::state::View::Mail;
                // mail of a background account: that one becomes active first
                if let Some(owner) = self.owner_of(&id)
                    && owner != self.active_id
                {
                    self.switch_account(&owner, cx);
                }
                // the mail can be in another folder or in Other: go there first, else the
                // list does not have it and nothing shows
                let found = self
                    .store
                    .lock()
                    .ok()
                    .and_then(|s| s.message(&id).ok().flatten());
                if let Some(m) = found {
                    if self.selected_folder.as_deref() != Some(m.folder_id.as_str()) {
                        self.select_folder(m.folder_id.clone());
                    }
                    if self.inbox_id.as_deref() == Some(m.folder_id.as_str()) {
                        self.focus_tab = if m.focused {
                            store::Focus::Focused
                        } else {
                            store::Focus::Other
                        };
                    }
                    self.show_results(None);
                    self.reload_from_store();
                    self.go_to_list_of(&m);
                }
                self.open_message(id, cx);
            }
            BellTarget::Event(id) => {
                self.cal.anchor = None;
                self.open_calendar(cx);
                self.cal.open = Some(id);
            }
            // the switch opens the refused mails of that account, the open one now
            BellTarget::Outbox(account) => {
                if account == self.active_id {
                    self.open_refused_for(&account, cx);
                } else {
                    self.switch_account(&account, cx);
                }
            }
        }
        cx.notify();
    }
}

impl Shell {
    /// The cards at the top right of the window, newest on top.
    pub(crate) fn toast_layer(
        &self,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use gpui::{
            InteractiveElement as _, IntoElement as _, ParentElement as _,
            StatefulInteractiveElement as _, Styled as _, div, px,
        };
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::{Sizable as _, h_flex, v_flex};
        // the undo card of an archive or a cleared bell goes with the cards
        let undo = self.undo_card(p, cx);
        if self.bell.toasts.is_empty() {
            return undo;
        }
        // under the tab row like the meeting panel: on 56 px it lay half over the
        // next meeting chip and the subject of it stuck out above the card
        let top = (crate::views::shell::TOP_BAR_H + crate::ribbon::TAB_ROW_H)
            * crate::theme::text_scale()
            + 8.;
        let mut col = v_flex().absolute().top(px(top)).right(px(16.)).gap_2();
        for (id, item, extra) in &self.bell.toasts {
            let (id, target) = (*id, item.target.clone());
            // a meeting reminder: closing, opening, snooze or join counts as answered
            let event = match &item.target {
                BellTarget::Event(eid) => Some(eid.clone()),
                BellTarget::Mail(_) | BellTarget::Outbox(_) => None,
            };
            let (ev_open, ev_close) = (event.clone(), event.clone());
            let actions = match &item.target {
                BellTarget::Outbox(acct) => Some(self.outbox_actions(id, acct, cx)),
                _ => event.map(|eid| self.reminder_actions(id, &eid, cx)),
            };
            let photo = match &item.target {
                BellTarget::Mail(mid) => self
                    .visible_messages()
                    .iter()
                    .find(|m| &m.id == mid)
                    .and_then(|m| self.photos.get(&m.from_address)),
                BellTarget::Event(_) | BellTarget::Outbox(_) => None,
            };
            col =
                col.child(
                    h_flex()
                        .id(("toast", id as usize))
                        .w(crate::theme::spx(380.))
                        .gap_3()
                        .p_3()
                        .items_start()
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.border)
                        .rounded_md()
                        .shadow_lg()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.bell.toasts.retain(|(t, _, _)| *t != id);
                            if let Some(eid) = &ev_open {
                                this.reminder_ack(eid);
                            }
                            this.bell_open(target.clone(), cx);
                        }))
                        // initials of who it is about: a refused mail gave "1M" from
                        // "1 mail not sent", like the bell panel it is the Local outbox
                        .child(crate::views::avatar::avatar(
                            match item.target {
                                BellTarget::Event(_) => tr!("Meeting"),
                                BellTarget::Outbox(_) => tr!("Local outbox"),
                                BellTarget::Mail(_) => item.title.as_str(),
                            },
                            photo,
                            36.,
                            self.scale,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    // two lines before the "…": the reason why a mail
                                    // was refused was cut after a few words
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .line_clamp(2)
                                        .text_ellipsis()
                                        .child(item.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(p.accent)
                                        .line_clamp(2)
                                        .text_ellipsis()
                                        .child(item.text.clone()),
                                )
                                .children(extra.as_deref().map(|t| {
                                    div().text_xs().text_color(p.muted).truncate().child(one_line(t, 200))
                                }))
                                .children(actions),
                        )
                        .child(
                            Button::new(("toast-close", id as usize))
                                .icon(gpui_kit::assets::IconName::Close)
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.bell.toasts.retain(|(t, _, _)| *t != id);
                                    if let Some(eid) = &ev_close {
                                        this.reminder_ack(eid);
                                    }
                                    cx.notify();
                                })),
                        ),
                );
        }
        match undo {
            // a plain layer without listeners, clicks go trough it
            Some(u) => Some(
                div()
                    .absolute()
                    .inset_0()
                    .child(col)
                    .child(u)
                    .into_any_element(),
            ),
            None => Some(col.into_any_element()),
        }
    }
}

impl Shell {
    /// Snooze and Join under a meeting reminder card, Join only with a meeting link.
    fn reminder_actions(&self, toast: u64, eid: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        use gpui::{IntoElement as _, ParentElement as _, Styled as _};
        use gpui_kit::assets::IconName;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::{Sizable as _, h_flex};
        let snooze_id = eid.to_owned();
        let snooze = Button::new(("toast-snooze", toast as usize))
            .icon(IconName::AlarmClock)
            .label(tr!("Snooze 5 min"))
            .small()
            .outline()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.bell.toasts.retain(|(t, _, _)| *t != toast);
                this.reminder_snooze(&snooze_id);
                cx.notify();
            }));
        let join = self.join_url(eid).map(|url| {
            let join_id = eid.to_owned();
            Button::new(("toast-join", toast as usize))
                .icon(IconName::Video)
                .label(tr!("Join"))
                .small()
                .primary()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.bell.toasts.retain(|(t, _, _)| *t != toast);
                    this.reminder_ack(&join_id);
                    this.open_link(&url, cx);
                    cx.notify();
                }))
        });
        h_flex()
            .gap_2()
            .pt_2()
            .items_center()
            .child(snooze)
            .children(join)
            .into_any_element()
    }

    /// the meetings of the coming hours the bell knows
    pub(crate) fn bell_upcoming(&self) -> &[mail::calendar::Event] {
        &self.bell.upcoming
    }

    /// The next meeting, opened from above the ribbon: at the right, over the rest.
    pub(crate) fn meeting_overlay(
        &self,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use gpui::{
            InteractiveElement as _, IntoElement as _, ParentElement as _,
            StatefulInteractiveElement as _, Styled as _,
        };
        let id = self.meeting_panel.as_ref()?;
        let e = self.bell.coming(id)?;
        Some(
            gpui_kit::component::v_flex()
                .id("meeting-overlay")
                // under the tab row with the meeting chip, a second click on it closes
                .absolute()
                .top(crate::theme::spx(
                    crate::views::shell::TOP_BAR_H + crate::ribbon::TAB_ROW_H,
                ))
                .right_0()
                .bottom_0()
                .w(crate::theme::spx(420.))
                .bg(p.surface)
                .border_l_1()
                .border_color(p.border)
                .shadow_lg()
                .overflow_y_scroll()
                .occlude()
                .child(self.cal_event_panel(e, p, cx))
                .into_any_element(),
        )
    }
}

/// What the notifications panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BellFilter {
    #[default]
    All,
    Mail,
    Mentions,
    Meetings,
}

impl BellFilter {
    pub const ALL: [BellFilter; 4] = [Self::All, Self::Mail, Self::Mentions, Self::Meetings];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("All"),
            Self::Mail => tr!("New mail"),
            Self::Mentions => tr!("Mentions me"),
            Self::Meetings => tr!("Meetings"),
        }
    }

    pub fn keeps(self, it: &BellItem) -> bool {
        match self {
            Self::All => true,
            Self::Mail => matches!(it.target, BellTarget::Mail(_)),
            Self::Mentions => it.mention,
            Self::Meetings => matches!(it.target, BellTarget::Event(_)),
        }
    }
}

/// "5 min ago", "2 h ago", "3 days ago": the age on a card.
pub fn age(when: i64, now: i64) -> String {
    let s = (now - when).max(0);
    match s {
        0..=59 => tr!("just now").into(),
        60..=3599 => tr!("{n} min ago", n = s / 60),
        3600..=86_399 => tr!("{n} h ago", n = s / 3600),
        86_400..=172_799 => tr!("yesterday").into(),
        _ => tr!("{n} days ago", n = s / 86_400),
    }
}

/// The next meeting to go to: not cancelled, not declined, not all day, not over yet.
/// The meetings still to come (or going on), in order of their start: not cancelled,
/// not all day, not declined.
pub fn coming_meetings(list: &[mail::calendar::Event], now: i64) -> Vec<&mail::calendar::Event> {
    let mut out: Vec<_> = list
        .iter()
        .filter(|e| {
            !e.is_cancelled
                && !e.all_day
                && e.end > now
                && e.response != mail::calendar::Response::Declined
        })
        .collect();
    out.sort_by_key(|e| e.start);
    out
}

/// Plays a sound of the sound theme once, for the preview in the settings, the same one
/// the notification plays. Linux: canberra-gtk-play where it is there (most desktops),
/// macos: afplay with the system sound, windows: the sound event of the toast.
pub(crate) fn play_sound(name: &str) {
    if !settings::SOUND_CHOICES.iter().any(|(n, _)| *n == name) {
        return;
    }
    #[cfg(windows)]
    {
        play_windows_event(settings::sound_for_os(name));
    }
    #[cfg(not(windows))]
    {
        if let Some((program, args)) = sound_command(name) {
            spawn_quiet(program, &args);
        }
    }
}

/// The program and its args that play `name` here, None where there is none.
#[cfg_attr(windows, allow(dead_code))]
fn sound_command(name: &str) -> Option<(&'static str, Vec<String>)> {
    if cfg!(target_os = "linux") {
        Some(("canberra-gtk-play", vec!["--id".into(), name.into()]))
    } else if cfg!(target_os = "macos") {
        let file = format!("/System/Library/Sounds/{}.aiff", settings::sound_for_os(name));
        Some(("/usr/bin/afplay", vec![file]))
    } else {
        None
    }
}

/// The toast sounds are events of the sound scheme ("Notification.Mail"), played async.
#[cfg(windows)]
fn play_windows_event(name: &str) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    let alias: Vec<u16> = format!("Notification.{name}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: a nul ended utf-16 string that lives during the call, no module
    let ok = unsafe {
        PlaySoundW(alias.as_ptr(), std::ptr::null_mut(), SND_ALIAS | SND_ASYNC | SND_NODEFAULT)
    };
    if ok == 0 {
        tracing::debug!("sound preview: no sound event Notification.{name}");
    }
}

#[cfg(not(windows))]
fn spawn_quiet(program: &str, args: &[String]) {
    let spawned = std::process::Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match spawned {
        // reap it in the background, no zombie stays behind
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => tracing::debug!("sound preview: {e}"),
    }
}

/// The text on one line, at most `max` chars: line breaks and runs of spaces become one
/// space. A card truncates, but a line break in the text still started a new line.
fn one_line(text: &str, max: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn the_preview_plays_the_sound_of_the_notification() {
        let (program, args) = sound_command("message-new-email").expect("a player");
        if cfg!(target_os = "macos") {
            assert_eq!(program, "/usr/bin/afplay");
            assert_eq!(args, vec!["/System/Library/Sounds/Glass.aiff"]);
        } else {
            assert_eq!(program, "canberra-gtk-play");
            assert_eq!(args, vec!["--id", "message-new-email"]);
        }
    }

    #[test]
    fn the_card_text_is_one_line() {
        assert_eq!(one_line("General\n\n\nRFCA   completed.\r\n\nGeneral", 120), "General RFCA completed. General");
        assert_eq!(one_line("abcdef", 3), "abc");
        assert_eq!(one_line("  \n ", 10), "");
    }

    #[test]
    fn ages_and_filters() {
        assert_eq!(age(100, 130), "just now");
        assert_eq!(age(0, 600), "10 min ago");
        assert_eq!(age(0, 7200), "2 h ago");
        assert_eq!(age(0, 90_000), "yesterday");
        assert_eq!(age(0, 3 * 86_400), "3 days ago");
        assert_eq!(age(500, 100), "just now", "a clock that went back");
        let mail = BellItem {
            when: 0,
            title: "Ann".into(),
            text: "Lunch".into(),
            target: BellTarget::Mail("m".into()),
            mention: true,
            from_address: None,
        };
        assert!(BellFilter::Mentions.keeps(&mail) && BellFilter::Mail.keeps(&mail));
        assert!(!BellFilter::Meetings.keeps(&mail));
    }
}
