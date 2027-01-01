// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The notifications panel of the bell, like outlook: a popup under the bell, a
//! filter, clear and settings on top, the cards per day, "all caught up" when empty.

use lang::tr;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::bell::{BellFilter, BellItem, BellTarget};
use crate::state::Shell;
use crate::theme::Palette;

impl Shell {
    /// The bell: the panel opens and closes, what was new is seen now.
    pub(crate) fn toggle_bell_panel(&mut self, cx: &mut Context<Self>) {
        self.bell_panel = !self.bell_panel;
        if self.bell_panel && self.demo {
            self.fill_demo_bell();
        }
        self.bell.unseen = 0;
        cx.notify();
    }

    /// The demo has no new mail coming in: made-up notifications of the mails in the
    /// list, more then fit, so the panel shows how it scrolls.
    fn fill_demo_bell(&mut self) {
        if !self.bell.items.is_empty() {
            return;
        }
        let now = chrono::Utc::now().timestamp();
        let mails: Vec<_> = self.messages.iter().take(6).cloned().collect();
        let rows: Vec<_> = mails.iter().cycle().take(12).enumerate().collect();
        // oldest first in, so the newest is on top
        for (i, m) in rows.into_iter().rev() {
            let ago = i64::try_from(i).unwrap_or(0) * 47 * 60;
            self.bell.push(crate::bell::BellItem {
                when: now - ago,
                title: m.from.clone(),
                text: m.subject.clone(),
                target: crate::bell::BellTarget::Mail(m.id.clone()),
                mention: m.mentioned,
                from_address: None,
            });
        }
    }

    pub(crate) fn bell_panel_view(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.bell_panel {
            return None;
        }
        let filter = self.bell_filter;
        let items: Vec<BellItem> = self
            .bell
            .items
            .iter()
            .filter(|it| filter.keeps(it))
            .cloned()
            .collect();
        let mut body = v_flex().gap_2().px_4().pb_4();
        if items.is_empty() {
            body = body.child(caught_up(p));
        }
        let now = chrono::Utc::now().timestamp();
        let today = chrono::Local::now().date_naive();
        let mut group: Option<String> = None;
        for (i, it) in items.iter().enumerate() {
            let label = crate::views::list::date_group(it.when, today);
            if group.as_deref() != Some(label.as_str()) {
                body = body.child(group_line(&label, p));
                group = Some(label);
            }
            body = body.child(self.bell_card(i, it, now, p, cx));
        }
        let panel = v_flex()
            .id("bell-panel")
            // a popup hanging under the bell like outlook, not a full column anymore
            .absolute()
            .top(crate::theme::spx(crate::views::shell::TOP_BAR_H - 4.))
            .right(px(8.))
            .w(crate::theme::spx(380.))
            .h(px(520.))
            .max_h(gpui::relative(0.85))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_lg()
            .shadow_lg()
            .overflow_hidden()
            .occlude()
            // a click in the panel is no click outside
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.bell_header(p, cx))
            .child(
                div()
                    .id("bell-list")
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    // a scrollbar to see and drag, the list had only the wheel and
                    // nothing said there was more under it
                    .overflow_y_scrollbar(),
            );
        // the whole window under it: a click outside (also on the bell) closes it
        let layer = div()
            .id("bell-layer")
            .absolute()
            .inset_0()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_bell_panel(cx);
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, _, _, cx| this.close_bell_panel(cx)),
            )
            .child(panel);
        Some(layer.into_any_element())
    }

    /// Esc, a click outside or the bell again.
    pub(crate) fn close_bell_panel(&mut self, cx: &mut Context<Self>) {
        if self.bell_panel {
            self.bell_panel = false;
            cx.notify();
        }
    }

    fn bell_header(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let current = self.bell_filter;
        let this = cx.entity().downgrade();
        let filter = Button::new("bell-filter")
            .icon(IconName::ListFilter)
            .small()
            .when(current != BellFilter::All, |b| b.outline())
            .when(current == BellFilter::All, |b| b.ghost())
            .tooltip(tr!("Show only some notifications"))
            .dropdown_menu(move |mut menu, _, _| {
                for f in BellFilter::ALL {
                    let t = this.clone();
                    menu = menu.item(
                        PopupMenuItem::new(f.label())
                            .checked(f == current)
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |s, cx| {
                                    s.bell_filter = f;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        h_flex()
            .items_center()
            .gap_1()
            .px_4()
            .py_3()
            .child(
                div()
                    .flex_1()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(tr!("Notifications")),
            )
            .child(filter)
            .child(
                Button::new("bell-clear")
                    .icon(IconName::Trash)
                    .small()
                    .ghost()
                    .tooltip(tr!("Clear all notifications"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let items = std::mem::take(&mut this.bell.items);
                        let unseen = std::mem::take(&mut this.bell.unseen);
                        if items.is_empty() {
                            return;
                        }
                        // one click by accident is easy, so it can come back
                        this.offer_undo(
                            tr!("Notifications cleared"),
                            Some(crate::undo::UndoAction::Notifications { items, unseen }),
                            cx,
                        );
                    })),
            )
            .child(
                Button::new("bell-settings")
                    .icon(IconName::Settings)
                    .small()
                    .ghost()
                    .tooltip(tr!("Notification settings"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.bell_panel = false;
                        this.open_section(crate::settings::Section::Notifications, window, cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("bell-close")
                    .icon(IconName::Close)
                    .small()
                    .ghost()
                    .tooltip(tr!("Close"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bell_panel = false;
                        cx.notify();
                    })),
            )
    }

    /// One notification: who (photo or initials with a small badge), what, how long ago.
    fn bell_card(
        &self,
        i: usize,
        it: &BellItem,
        now: i64,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (badge, what) = match (&it.target, it.mention) {
            (BellTarget::Event(_), _) => (IconName::Calendar, it.text.clone()),
            (BellTarget::Mail(_), true) => {
                (IconName::AtSign, tr!("{title} mentioned you", title = it.title))
            }
            (BellTarget::Mail(_), false) => (IconName::Mail, it.title.clone()),
            (BellTarget::Outbox(_), _) => (IconName::Mail, it.text.clone()),
        };
        // a meeting has no sender: its subject is the title
        let (subject, who) = match it.target {
            BellTarget::Event(_) => (it.title.clone(), what),
            BellTarget::Mail(_) => (it.text.clone(), what),
            BellTarget::Outbox(_) => (it.title.clone(), what),
        };
        let photo = it.from_address.as_ref().and_then(|a| self.photos.get(a));
        let face = match it.target {
            BellTarget::Event(_) => tr!("Meeting").to_owned(),
            BellTarget::Mail(_) => it.title.clone(),
            BellTarget::Outbox(_) => tr!("Local outbox").to_owned(),
        };
        let target = it.target.clone();
        let hover = p.raised;
        div()
            .id(("bell-card", i))
            .flex()
            .gap_3()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(p.border)
            .bg(p.bg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.bell_panel = false;
                this.bell_open(target.clone(), cx);
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(crate::views::avatar::avatar(&face, photo, 36., self.scale))
                    .child(
                        div()
                            .absolute()
                            .right(px(-4.))
                            .bottom(px(-4.))
                            .size(px(18.))
                            .rounded_full()
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(p.accent)
                            .child(badge),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    // who first and bright, what under it in grey: the other way the
                    // subject was cut off after a few words and the name stood under it
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(p.text)
                                    .child(who),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(crate::bell::age(it.when, now)),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(subject),
                    ),
            )
    }
}

/// The empty panel: nothing to see, said kindly.
fn caught_up(p: &Palette) -> gpui::Div {
    v_flex()
        .items_center()
        .gap_2()
        .py_8()
        .child(div().text_color(p.accent).child(IconName::BellRing))
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(tr!("You're all caught up")),
        )
        .child(
            div()
                .text_sm()
                .text_color(p.muted)
                .child(tr!("No new notifications")),
        )
}

/// "Today", "Yesterday"...: a line with the day in the middle.
fn group_line(label: &str, p: &Palette) -> gpui::Div {
    h_flex()
        .items_center()
        .gap_2()
        .pt_3()
        .child(div().flex_1().h(px(1.)).bg(p.border))
        .child(div().text_xs().text_color(p.muted).child(label.to_owned()))
        .child(div().flex_1().h(px(1.)).bg(p.border))
}
