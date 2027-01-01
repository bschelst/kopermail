// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mails being written as tabs in the main window, like outlook on the web: the mail
//! list is the first tab at the bottom, every new mail or reply gets a tab next to it.
//! The x saves and closes, the pop-out button in the mail moves it to its own window.

use lang::tr;
use gpui::{
    AppContext as _, Context, Div, EntityId, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};

use crate::compose::ComposeView;
use crate::state::Shell;
use crate::theme::Palette;

/// at most this many mails open as tabs, more is not workable anyway
const MAX_TABS: usize = 12;

impl Shell {
    /// Make the tabs asked for since the last frame (a view needs the window).
    pub(crate) fn take_pending_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_compose.is_empty() {
            return;
        }
        for init in std::mem::take(&mut self.pending_compose) {
            if self.compose_tabs.len() >= MAX_TABS {
                self.notice = Some(tr!(
                    "{max} mails are open already, close one first", max = MAX_TABS));
                break;
            }
            let view = cx.new(|cx| ComposeView::new(init, window, cx));
            self.compose_tabs.push(view);
            self.compose_active = Some(self.compose_tabs.len() - 1);
            self.ribbon_compose = true;
        }
        cx.notify();
    }

    pub(crate) fn close_compose_tab(&mut self, id: EntityId, cx: &mut Context<Self>) {
        self.compose_tabs.retain(|v| v.entity_id() != id);
        // back to the mail list, like outlook after send
        self.compose_active = None;
        cx.notify();
    }

    /// The same mail (typed text and all) into a window of its own.
    pub(crate) fn pop_out_compose(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(i) = self.compose_tabs.iter().position(|v| v.entity_id() == id) else {
            return;
        };
        let view = self.compose_tabs.remove(i);
        self.compose_active = None;
        let title = view.read(cx).tab_title(cx);
        view.update(cx, |v, _| v.embedded = false);
        // after this update: the window draws at once and the compose reads the shell
        let me = cx.entity().downgrade();
        let system_bar = self.settings.appearance.system_title_bar;
        cx.defer(move |cx| {
            if let Err(e) = crate::compose::open_window_for(title, system_bar, cx, move |_, _| view)
            {
                let _ = me.update(cx, |s, cx| {
                    s.notice = Some(tr!("Cannot open the window: {e}", e = e));
                    cx.notify();
                });
            }
        });
        cx.notify();
    }

    /// The tab strip at the bottom: the mail list, then one tab per mail being written.
    pub(crate) fn compose_tab_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.compose_tabs.is_empty() {
            return None;
        }
        // always the same name, the subject of the selected mail made it jump around
        let list_title = String::from(tr!("Mail"));
        // a box per tab like outlook: light grey, a thin border, the open one lit up
        let tab = |id: (&'static str, usize), active: bool, p: &Palette| {
            let hover = p.selected;
            h_flex()
                .id(id)
                .h(px(32.))
                .max_w(crate::theme::spx(240.))
                .px_3()
                .gap_2()
                .items_center()
                .text_sm()
                .cursor_pointer()
                .rounded_md()
                .border_1()
                .border_color(if active { p.accent } else { p.border })
                .bg(if active { p.selected } else { p.raised })
                .when(active, |d| d.text_color(p.text))
                .when(!active, |d| d.text_color(p.muted))
                .hover(move |s| s.bg(hover))
        };
        let mut bar = h_flex()
            .flex_none()
            .gap_1p5()
            .px_2()
            .py_1p5()
            .bg(p.bg)
            .border_t_1()
            .border_color(p.border)
            .child(
                tab(("compose-tab-list", 0), self.compose_active.is_none(), p)
                    .child(div().truncate().child(SharedString::from(list_title)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.compose_active = None;
                        cx.notify();
                    })),
            );
        // a mail of the list is dragged right now: every tab says it can be dropped there
        let dragging = self.rows_dragged.get() && cx.has_active_drag();
        if !dragging {
            self.rows_dragged.set(false);
        }
        for (i, view) in self.compose_tabs.iter().enumerate() {
            let title = view.read(cx).tab_title(cx);
            let title = if dragging { tr!("Attach to {title}", title = title) } else { title };
            let close = view.clone();
            let target = view.downgrade();
            let accent = p.accent;
            bar = bar.child(
                tab(("compose-tab", i), self.compose_active == Some(i), p)
                    // a mail dragged on the tab is attached to that mail, like outlook
                    // only a fill: the text keeps the colour it got at layout, so on a full
                    // accent it was not readable
                    .drag_over::<crate::views::drag::DraggedMails>(move |s, _, _, _| {
                        s.bg(accent.opacity(0.28))
                    })
                    .when(dragging, |d| d.border_dashed().border_color(accent).text_color(accent))
                    .on_drop(cx.listener(move |this, d: &crate::views::drag::DraggedMails, _, cx| {
                        this.attach_mails(&d.ids, target.clone(), cx);
                        cx.notify();
                    }))
                    .child(div().flex_none().child(if dragging { IconName::Paperclip } else { IconName::SquarePen }))
                    .child(div().truncate().child(SharedString::from(title)))
                    .child(
                        Button::new(("compose-tab-close", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip(tr!("Save to Drafts and close"))
                            // no tab stop: a Tab plus Space from the mail landed here and
                            // closed the draft by acident
                            .tab_stop(false)
                            // straight to the mail, not through this window: closing the
                            // tab updates this window, that can not happen inside itself
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                close.update(cx, |v, cx| v.close_request(window, cx));
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.compose_active = Some(i);
                        this.ribbon_compose = true;
                        cx.notify();
                    })),
            );
        }
        Some(bar)
    }
}
