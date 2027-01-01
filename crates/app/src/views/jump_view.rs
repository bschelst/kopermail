// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Ctrl+K: the quick jump list in the middle of the window. The field filters at once
//! on what is in memory, the mails and seen addresses come from the cache a moment
//! later (off the ui thread, after a short pause in the typing).

use lang::tr;
use std::collections::HashSet;
use std::time::Duration;

use gpui::AppContext as _;
use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};

use super::jump::{self, Cmd, Group, Item, Look, Row, Sources, Target};
use crate::state::{Shell, View};
use crate::theme::Palette;

/// pause in the typing before the cache is asked
const DEBOUNCE: Duration = Duration::from_millis(150);
const WIDTH: f32 = 640.;
const LIST_H: f32 = 420.;

/// mails of the cache: (account, folder, id, subject, from, received)
type MailHit = (String, String, String, String, String, i64);

pub(crate) struct JumpOpen {
    input: gpui::Entity<InputState>,
    _sub: gpui::Subscription,
    sel: usize,
    items: Vec<Item>,
    rows: Vec<Row>,
    open: HashSet<Group>,
    mails: Vec<MailHit>,
    addresses: Vec<String>,
    scroll: ScrollHandle,
    back: Option<FocusHandle>,
    /// opened with Ctrl+Shift+V: only folders, a pick moves the mails there
    moving: bool,
}

#[derive(Default)]
pub(crate) struct JumpState {
    pub(crate) open: Option<JumpOpen>,
    recent: Vec<Item>,
    ticket: u64,
}

impl JumpState {
    /// The recent picks go, their texts are made in the language of the pick.
    pub(crate) fn forget_recent(&mut self) {
        self.recent.clear();
    }

    /// An account is removed: its recent picks and hits go, and a search that still
    /// runs may not bring them back.
    pub(crate) fn forget_account(&mut self, id: &str) {
        self.recent = jump::without_account(&self.recent, id);
        self.ticket = self.ticket.wrapping_add(1);
        if let Some(o) = self.open.as_mut() {
            o.mails.retain(|m| m.0 != id);
            o.addresses.clear();
            o.items = jump::without_account(&o.items, id);
            o.rows = jump::rows(&o.items, &o.open);
            o.sel = jump::first(&o.rows);
        }
    }
}

impl Shell {
    /// Ctrl+K or a click on the key chip of the search box.
    pub(crate) fn open_jump(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.open_jump_as(false, window, cx);
    }

    /// Ctrl+Shift+V: the same box, with only the folders to move the mails to.
    pub(crate) fn open_move_jump(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.targets().is_empty() {
            self.notice = Some(tr!("Select a mail first").into());
            cx.notify();
            return;
        }
        if self.archive_read_only() {
            cx.notify();
            return;
        }
        // a open jump box of the other kind goes first
        if self.jump.open.as_ref().is_some_and(|o| !o.moving) {
            self.close_jump(window, cx);
        }
        self.open_jump_as(true, window, cx);
    }

    fn open_jump_as(&mut self, moving: bool, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(o) = &self.jump.open {
            // open already: back to its field
            let i = o.input.clone();
            i.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if moving {
                tr!("Move to folder: type a part of the name")
            } else {
                tr!("Jump to a mail, folder, person, event or setting")
            })
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, i, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = i.read(cx).value().to_string();
                    this.jump_typed(q, cx);
                }
                InputEvent::PressEnter { .. } => this.jump_pick(None, window, cx),
                _ => {}
            },
        );
        if !moving && !self.people.loaded && !self.people.loading {
            self.load_people(cx);
        }
        self.jump.open = Some(JumpOpen {
            input,
            _sub: sub,
            sel: 0,
            items: Vec::new(),
            rows: Vec::new(),
            open: HashSet::new(),
            mails: Vec::new(),
            addresses: Vec::new(),
            scroll: ScrollHandle::new(),
            back: window.focused(cx),
            // all folders at once, no Show more
            moving,
        });
        if moving && let Some(o) = self.jump.open.as_mut() {
            o.open.insert(Group::Folders);
        }
        self.jump_rebuild(cx);
        cx.notify();
    }

    pub(crate) fn close_jump(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(o) = self.jump.open.take() {
            match o.back {
                Some(f) => window.focus(&f, cx),
                None => window.focus(&self.focus, cx),
            }
        }
        cx.notify();
    }

    fn jump_query(&self, cx: &gpui::App) -> String {
        self.jump
            .open
            .as_ref()
            .map(|o| o.input.read(cx).value().trim().to_owned())
            .unwrap_or_default()
    }

    /// The text changed: the list at once, the cache after a pause.
    fn jump_typed(&mut self, q: String, cx: &mut Context<Self>) {
        self.jump.ticket += 1;
        let ticket = self.jump.ticket;
        if let Some(o) = self.jump.open.as_mut() {
            o.open.clear();
            if o.moving {
                o.open.insert(Group::Folders);
            }
            if q.trim().chars().count() < 2 {
                o.mails.clear();
                o.addresses.clear();
            }
        }
        self.jump_rebuild(cx);
        let q = q.trim().to_owned();
        // moving: only folders, the cache has nothing to add
        if q.chars().count() < 2 || self.jump.open.as_ref().is_some_and(|o| o.moving) {
            return;
        }
        let mut stores = vec![(self.active_id.clone(), self.store.clone())];
        stores.extend(self.others.iter().map(|o| (o.id.clone(), o.store.clone())));
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let still = this.update(cx, |s, _| s.jump.ticket == ticket && s.jump.open.is_some());
            if !matches!(still, Ok(true)) {
                return;
            }
            let asked = q.clone();
            let job = rt.spawn_blocking(move || ask_cache(&stores, &asked));
            let Ok((mails, addresses)) = job.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if s.jump.ticket != ticket {
                    return;
                }
                if let Some(o) = s.jump.open.as_mut() {
                    o.mails = mails;
                    o.addresses = addresses;
                }
                s.jump_rebuild(cx);
            });
        })
        .detach();
    }

    /// What the shell knows now, for jump::build.
    fn jump_sources(&self, o: &JumpOpen) -> Sources {
        let favs: HashSet<String> = self.favorite_ids().into_iter().collect();
        let mut folders = Vec::new();
        let mut accounts = vec![(self.active_id.clone(), self.account_name(&self.active_id))];
        let own = self.account_name(&self.active_id);
        // hidden folders stay out of the jump list too, like in the folder pane
        folders.extend(self.shown_folders(&self.active_id).into_iter().map(|f| {
            let fav = favs.contains(&f.id);
            (self.active_id.clone(), own.clone(), f.id, f.name, fav)
        }));
        for a in &self.others {
            let name = self.account_name(&a.id);
            accounts.push((a.id.clone(), name.clone()));
            folders.extend(self.shown_folders(&a.id).into_iter().map(|f| {
                let fav = favs.contains(&f.id);
                (a.id.clone(), name.clone(), f.id, f.name, fav)
            }));
        }
        let contacts = self
            .people
            .list
            .iter()
            .map(|c| {
                (
                    c.id.clone(),
                    c.display_name.clone(),
                    c.emails.first().cloned().unwrap_or_default(),
                    c.company.clone(),
                )
            })
            .collect();
        let events = self
            .cal
            .all
            .iter()
            .chain(
                self.cal
                    .cache
                    .iter()
                    .flat_map(|(_, c)| c.ranges.iter().flat_map(|(_, _, ev)| ev.iter())),
            )
            .filter(|e| !e.is_cancelled)
            .map(|e| (e.id.clone(), e.subject.clone(), e.start, e.location.clone()))
            .collect();
        Sources {
            folders,
            accounts,
            contacts,
            addresses: o.addresses.clone(),
            mails: o.mails.clone(),
            events,
            recent: self.jump.recent.clone(),
            now: chrono::Utc::now().timestamp(),
            groups: self
                .settings
                .account_groups
                .groups
                .iter()
                .map(|g| (g.id.clone(), g.name.clone()))
                .collect(),
            hidden_sections: crate::views::jump::all_sections()
                .into_iter()
                .filter(|sec| !self.section_applies(*sec))
                .collect(),
        }
    }

    fn jump_rebuild(&mut self, cx: &mut Context<Self>) {
        let q = self.jump_query(cx);
        let Some(o) = self.jump.open.as_ref() else {
            return;
        };
        let src = self.jump_sources(o);
        let fmt = self.settings.regional.day_and_time();
        let when = move |t: i64| crate::views::list::short_date(t, fmt);
        let can_offline =
            !self.demo && matches!(self.session, outlook_core::SessionState::Ready { .. });
        let items = if o.moving {
            jump::move_folders(&src, &self.active_id, self.selected_folder.as_deref(), &q)
        } else {
            jump::build(&src, &q, can_offline, &when)
        };
        if let Some(o) = self.jump.open.as_mut() {
            o.rows = jump::rows(&items, &o.open);
            o.items = items;
            o.sel = jump::first(&o.rows);
            o.scroll.scroll_to_item(0);
        }
        cx.notify();
    }

    fn jump_step(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(o) = self.jump.open.as_mut() {
            o.sel = jump::step(&o.rows, o.sel, down);
            o.scroll.scroll_to_item(o.sel);
            cx.notify();
        }
    }

    /// Enter or a click: the marked line (or line `at`).
    fn jump_pick(&mut self, at: Option<usize>, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(o) = self.jump.open.as_mut() else {
            return;
        };
        let at = at.unwrap_or(o.sel);
        match o.rows.get(at).copied() {
            Some(Row::More(g, _)) => {
                o.open.insert(g);
                o.rows = jump::rows(&o.items, &o.open);
                o.sel = at.min(o.rows.len().saturating_sub(1));
                cx.notify();
            }
            Some(Row::Hit(i)) => {
                let Some(item) = o.items.get(i).cloned() else {
                    return;
                };
                let moving = o.moving;
                if moving {
                    self.close_jump(window, cx);
                    if let Target::Folder { id, .. } = item.target {
                        self.move_targets(mail::MoveTarget::Folder(id), cx);
                    }
                    return;
                }
                self.jump.recent = jump::remember(&self.jump.recent, &item);
                self.close_jump(window, cx);
                self.jump_go(item.target, window, cx);
                // the keys go on working on the page it opened
                if window.focused(cx).is_none() {
                    window.focus(&self.focus, cx);
                }
            }
            _ => {}
        }
    }

    fn jump_go(&mut self, t: Target, window: &mut gpui::Window, cx: &mut Context<Self>) {
        match t {
            Target::Folder { account, id } => {
                self.go_module(View::Mail, window, cx);
                self.open_folder_of(&account, id, cx);
            }
            Target::Account(id) => {
                self.go_module(View::Mail, window, cx);
                if id != self.active_id {
                    self.switch_account(&id, cx);
                }
            }
            Target::Contact(id) => {
                self.open_people(window, cx);
                self.people.open = Some(id);
            }
            Target::Address(a) => self.compose_to(a, cx),
            Target::Mail {
                account,
                folder,
                id,
            } => {
                self.go_module(View::Mail, window, cx);
                self.open_folder_of(&account, folder, cx);
                self.open_message(id, cx);
            }
            Target::Event { id, start } => {
                self.open_calendar(cx);
                if let Some(t) = chrono::DateTime::from_timestamp(start, 0) {
                    self.cal.anchor = Some(t.with_timezone(&chrono::Local).date_naive());
                }
                self.cal.form = None;
                self.cal.open = Some(id);
                self.load_calendar(false, cx);
            }
            Target::Settings(s) => self.open_section(s, window, cx),
            Target::Command(c) => self.jump_command(c, window, cx),
            Target::Group(g) => {
                self.go_module(View::Mail, window, cx);
                self.choose_group(g, cx);
            }
        }
        cx.notify();
    }

    fn jump_command(&mut self, c: Cmd, window: &mut gpui::Window, cx: &mut Context<Self>) {
        match c {
            Cmd::NewMail => self.open_compose(mail::ComposeKind::New, cx),
            Cmd::NewEvent => {
                self.open_calendar(cx);
                self.new_event(None, window, cx);
            }
            Cmd::NewContact => {
                self.open_people(window, cx);
                self.edit_contact(None, window, cx);
            }
            Cmd::Sync => self.start_sync(Duration::ZERO, cx),
            Cmd::GoOffline => self.ask(
                tr!("Go offline?"),
                tr!("Syncing and sending stop until you sign in again. Your cached mail stays readable."),
                tr!("Go offline"),
                false,
                |s, cx| {
                    s.stop_session();
                    cx.notify();
                },
                cx,
            ),
            Cmd::Stats => self.go_module(View::Stats, window, cx),
            Cmd::Calendar => self.go_module(View::Calendar, window, cx),
            Cmd::People => self.go_module(View::People, window, cx),
            Cmd::Todo => self.go_module(View::Todo, window, cx),
            Cmd::Shortcuts => self.open_section(crate::settings::Section::Shortcuts, window, cx),
        }
    }

    /// The layer over the window, None while it is shut.
    pub(crate) fn jump_layer(
        &self,
        p: &Palette,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let o = self.jump.open.as_ref()?;
        let scale = window.scale_factor();
        let mut list = div()
            .id("jump-list")
            .track_scroll(&o.scroll)
            .max_h(px(LIST_H))
            .overflow_y_scroll()
            .py_1();
        for (n, row) in o.rows.iter().enumerate() {
            list = list.child(self.jump_row(p, o, n, *row, scale, cx));
        }
        if o.items.is_empty() {
            list = list.child(
                div()
                    .px_4()
                    .py_3()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Nothing found")),
            );
        }
        let w = (f32::from(window.viewport_size().width) - 32.).clamp(280., WIDTH);
        let panel = v_flex()
            .id("jump-panel")
            .w(px(w))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .shadow_lg()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // the arrows are bound to the mail list (next / previous mail): here they move the mark
            .capture_action(cx.listener(|this, _: &super::shell::NextMessage, _, cx| {
                this.jump_step(true, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &super::shell::PrevMessage, _, cx| {
                this.jump_step(false, cx);
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                let m = &ev.keystroke.modifiers;
                match ev.keystroke.key.as_str() {
                    "down" => this.jump_step(true, cx),
                    "up" => this.jump_step(false, cx),
                    "tab" if !m.shift => this.jump_step(true, cx),
                    "tab" => this.jump_step(false, cx),
                    "escape" => this.close_jump(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div().p_2().border_b_1().border_color(p.border).child(
                    Input::new(&o.input)
                        .prefix(div().text_color(p.muted).child(IconName::Search))
                        .appearance(false),
                ),
            )
            .child(list)
            .child(
                h_flex()
                    .px_3()
                    .py_1p5()
                    .border_t_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.muted)
                    .child(if o.moving {
                        tr!("Enter to move · Arrows to select · Esc to close")
                    } else {
                        tr!("Enter to open · Arrows to select · Esc to close")
                    }),
            );
        Some(
            div()
                .id("jump-layer")
                .absolute()
                .inset_0()
                .bg(gpui::black().opacity(0.25))
                .flex()
                .flex_col()
                .items_center()
                .pt(px(72.))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_jump(window, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }

    fn jump_row(
        &self,
        p: &Palette,
        o: &JumpOpen,
        n: usize,
        row: Row,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = n == o.sel;
        let line = |id: (&'static str, usize)| {
            h_flex()
                .id(id)
                .mx_1()
                .px_3()
                .gap_3()
                .items_center()
                .rounded_sm()
                .cursor_pointer()
                .when(on, |d| d.bg(p.selected))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if let Some(o) = this.jump.open.as_mut().filter(|o| *over && o.sel != n) {
                        o.sel = n;
                        cx.notify();
                    }
                }))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.jump_pick(Some(n), window, cx)),
                )
        };
        match row {
            Row::Header(g) => div()
                .px_4()
                .pt_2()
                .pb_0p5()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(g.label())
                .into_any_element(),
            Row::More(_, left) => line(("jump-more", n))
                .py_1()
                .text_sm()
                .text_color(p.accent)
                .child(div().w(px(24.)))
                .child(tr!("Show more ({left})", left = left))
                .into_any_element(),
            Row::Hit(i) => {
                let Some(it) = o.items.get(i) else {
                    return div().into_any_element();
                };
                let look = match &it.look {
                    Look::Avatar(name) => {
                        let photo = name.contains('@').then(|| self.photos.get(name)).flatten();
                        crate::views::avatar::avatar(name, photo, 24., scale)
                    }
                    Look::Icon(icon) => div()
                        .size(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(p.accent)
                        .child(Icon::new(*icon).size(px(16.)))
                        .into_any_element(),
                };
                line(("jump-hit", n))
                    .py_1p5()
                    .child(look)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.text)
                                    .truncate()
                                    .child(it.title.clone()),
                            )
                            .when(!it.sub.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .truncate()
                                        .child(it.sub.clone()),
                                )
                            }),
                    )
                    .into_any_element()
            }
        }
    }
}

/// Mails and seen addresses of all accounts for `q`, newest first. Runs off the ui thread.
fn ask_cache(
    stores: &[(String, std::sync::Arc<std::sync::Mutex<store::Store>>)],
    q: &str,
) -> (Vec<MailHit>, Vec<String>) {
    let mut mails: Vec<MailHit> = Vec::new();
    let mut addresses = Vec::new();
    for (i, (acc, store)) in stores.iter().enumerate() {
        let Ok(s) = store.lock() else {
            continue;
        };
        let hits = s.search(q, jump::MAIL_MAX as u32).unwrap_or_default();
        mails.extend(hits.into_iter().map(|m| {
            (
                acc.clone(),
                m.folder_id,
                m.id,
                m.subject,
                m.from,
                m.received,
            )
        }));
        if i == 0 {
            addresses = s.suggest_addresses(q, 6).unwrap_or_default();
        }
    }
    mails.sort_by_key(|m| std::cmp::Reverse(m.5));
    mails.truncate(jump::MAIL_MAX);
    (mails, addresses)
}
