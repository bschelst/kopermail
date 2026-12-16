// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Message list: sender and date, subject with flag and attachment marks, one preview line.

use std::rc::Rc;

use chrono::{DateTime, Datelike as _, Local};
use gpui::{Context, Div, FontWeight, ParentElement, SharedString, Styled, div, prelude::*, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use outlook_core::MessageSummary;
use settings::TimeFormat;

use crate::state::Shell;
use crate::theme::Palette;

impl Shell {
    /// The folder of a mail under a opened conversation, when it is not this folder.
    pub(super) fn other_folder_name(&self, m: &MessageSummary) -> Option<String> {
        super::conv::other_folder(m, self.selected_folder.as_deref(), &self.folders)
    }

    pub(super) fn list_title(&self) -> String {
        match &self.search_results {
            Some(r) => format!("Search results ({})", r.len()),
            None if self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES) => {
                self.combined_title()
            }
            None if self.selected_folder.as_deref() == Some(crate::accounts::OUTBOX) => {
                "Local outbox".into()
            }
            None if self.selected_folder.as_deref() == Some(crate::accounts::LOCAL_DRAFTS) => {
                "Local drafts".into()
            }
            None if self.in_search_folder() => self
                .search_folder_title()
                .unwrap_or_else(|| "Search folder".into()),
            None => self
                .selected_folder
                .as_ref()
                .and_then(|id| self.folders.iter().find(|f| &f.id == id))
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "Mail".into()),
        }
    }

    pub(super) fn message_pane(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let p = &p.area(::settings::ThemeArea::List);
        let list = self.visible_messages();
        let busy = self.fetching_older
            || (self.in_archive() && self.archive.list_loading)
            || (self.in_pst() && self.pst.list_loading)
            || (self.in_search_folder() && self.search_folders.loading);
        let look = RowLook {
            compact: self.settings.appearance.compact,
            fmt: self.settings.regional.day_and_time(),
            show_to: self.list_shows_to(),
            preview: self.settings.mail.list_preview,
            wide: self.settings.mail.reading_pane != settings::ReadingPane::Right,
        };
        // the column view of outlook desktop: one table row per mail
        let columns = self.settings.list_columns.layout == settings::ListLayout::Columns;
        let items = Rc::new(self.list_items(columns, look.show_to));
        self.sync_list_state(&items, columns, look);
        // what a drag of a picked mail takes along, made once per frame and shared by
        // the rows (before: a copy of the whole pick for every row, n x n with select all)
        *self.drag_cache.borrow_mut() =
            (self.selection.len() > 1).then(|| self.selection.iter().cloned().collect());
        let fit = Rc::new(if columns {
            self.column_fit()
        } else {
            Vec::new()
        });
        let pal = *p;
        let row_fit = fit.clone();
        // only the rows on screen are built, the list measures them as they come in
        let render = cx.processor(
            move |this: &mut Shell, ix: usize, _, cx| match items.get(ix) {
                Some(item) => this.list_item(item, busy, columns, look, &row_fit, &pal, cx),
                None => div().into_any_element(),
            },
        );
        let rows = gpui::list(self.list_state.clone(), render).size_full();
        let show_tabs = self.search_results.is_none() && self.list_focus() != store::Focus::All;
        let tab =
            |id: &'static str, label: &'static str, f: store::Focus, cx: &mut Context<Self>| {
                let on = self.focus_tab == f;
                div()
                    .id(id)
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if on {
                        p.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if on { p.text } else { p.muted })
                    .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.focus_tab = f;
                        this.selected_message = None;
                        this.selection.clear();
                        this.reload_from_store();
                        this.fill_short_list(cx);
                        cx.notify();
                    }))
                    .child(label)
            };
        let all_checked = !list.is_empty() && list.iter().all(|m| self.selection.contains(&m.id));
        let check_all = div()
            .id("check-all")
            .mx_2()
            .size(px(18.))
            .flex_none()
            .border_1()
            .rounded_sm()
            .border_color(if all_checked { p.accent } else { p.muted })
            .bg(if all_checked { p.accent } else { p.surface })
            .text_color(p.on_accent)
            .text_xs()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(all_checked, |d| d.child(IconName::Check))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_check_all();
                cx.notify();
            }));
        let tabs = show_tabs.then(|| {
            h_flex()
                .px_2()
                .items_center()
                .border_b_1()
                .border_color(p.border)
                .child(check_all)
                .child(tab("tab-focused", "Focused", store::Focus::Focused, cx))
                .child(tab("tab-other", "Other", store::Focus::Other, cx))
        });
        let root = v_flex().size_full().bg(p.bg);
        crate::theme::backdrop(root, ::settings::ThemeArea::List, p, cx)
            .children(tabs)
            .child(self.list_title_row(busy && list.is_empty(), list.len(), p, cx))
            .children(self.search_actions(p, cx))
            .children(self.search_chips(p, cx))
            .children(if columns {
                Some(self.column_header(&fit, p, cx).into_any_element())
            } else {
                self.wide_header(p).map(IntoElement::into_any_element)
            })
            .child(
                div()
                    .id("message-list")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    // no browser start on hover anymore, it cost some 450 MB for every
                    // mouse that only passed over the list. The click starts it
                    .child(rows)
                    .vertical_scrollbar(&self.list_state),
            )
    }

    /// The mail at `msg_ix` of the visible list scrolled into view. Up and down and the
    /// page keys open mail below the bottom, the list stayed where it was.
    pub(crate) fn reveal_in_list(&self, msg_ix: usize) {
        let columns = self.settings.list_columns.layout == settings::ListLayout::Columns;
        let items = self.list_items(columns, self.list_shows_to());
        let at = items
            .iter()
            .position(|it| matches!(it, ListItem::Mail(i) if *i == msg_ix));
        // the head of its day group above it too when it is the first of the day
        let at = at.map(|a| match a.checked_sub(1).and_then(|b| items.get(b)) {
            Some(ListItem::Group { .. }) if msg_ix == 0 => a - 1,
            _ => a,
        });
        if let Some(a) = at.filter(|a| *a < self.list_state.item_count()) {
            self.list_state.scroll_to_reveal_item(a);
        }
    }

    /// The entries of the list in order: the Other line, day groups, mails, the end.
    fn list_items(&self, columns: bool, show_to: bool) -> Vec<ListItem> {
        // --demo --demo-open=starting: only the start screen, for screenshots of it
        if demo_starting() {
            return vec![ListItem::Empty];
        }
        let list = self.visible_messages();
        let mut items = Vec::with_capacity(list.len() + 8);
        if self.other_summary.is_some() {
            items.push(ListItem::Other);
        }
        if list.is_empty() {
            items.push(ListItem::Empty);
        }
        let grouped = !columns || self.settings.list_columns.in_groups;
        let sort = self.list_sort;
        let today = Local::now().date_naive();
        let mut group: Option<String> = None;
        let mut group_hidden = false;
        for (i, m) in list.iter().enumerate() {
            if grouped {
                // a header for each day group, like outlook: Today, Yesterday, ...
                // by date the day groups, else the groups of the sort (A, B... for From)
                let label = if sort == crate::list_view::SortBy::Date {
                    date_group(m.received, today)
                } else {
                    crate::list_view::group_of(m, sort, show_to)
                };
                if group.as_deref() != Some(label.as_str()) {
                    group_hidden = self.collapsed_groups.contains(&label);
                    items.push(ListItem::Group {
                        ix: i,
                        label: label.clone(),
                        hidden: group_hidden,
                    });
                    group = Some(label);
                }
            }
            if !group_hidden {
                items.push(ListItem::Mail(i));
            }
        }
        items.push(ListItem::Footer);
        items
    }

    /// The list keeps the measured heights of its entries; when the entries change they
    /// are measured again. An other folder or search starts at the top, the same folder
    /// with new mail keeps its place.
    fn sync_list_state(&self, items: &[ListItem], columns: bool, look: RowLook) {
        use std::hash::{Hash as _, Hasher as _};
        let mut scope = std::collections::hash_map::DefaultHasher::new();
        self.selected_folder.hash(&mut scope);
        self.search_results.is_some().hash(&mut scope);
        self.server_search.hash(&mut scope);
        format!("{:?}", self.focus_tab).hash(&mut scope);
        let mut shape = std::collections::hash_map::DefaultHasher::new();
        (columns, look.compact, look.preview, look.wide, look.show_to).hash(&mut shape);
        // bigger text makes every row higher
        self.settings.appearance.font_size.to_bits().hash(&mut shape);
        let list = self.visible_messages();
        for item in items {
            match item {
                ListItem::Mail(i) => {
                    let id = &list[*i].id;
                    id.hash(&mut shape);
                    // the thumbnail comes later and makes the row higher: measure it
                    // again then, else the picture lays over the next mail
                    let thumb = !look.compact
                        && self.settings.mail.list_thumbs
                        && self.thumbs.get(id).is_some();
                    thumb.hash(&mut shape);
                }
                ListItem::Group { label, hidden, .. } => (label, hidden).hash(&mut shape),
                other => std::mem::discriminant(other).hash(&mut shape),
            }
        }
        let now = (scope.finish(), shape.finish());
        let before = self.list_shape.replace(now);
        let state = &self.list_state;
        if before == now && state.item_count() == items.len() {
            return;
        }
        let top = state.logical_scroll_top();
        state.reset(items.len());
        // same folder: stay where the user was
        if before.0 == now.0 && top.item_ix < items.len() {
            state.scroll_to(top);
        }
    }

    /// One entry of the list, built only when it is on screen.
    #[allow(clippy::too_many_arguments)]
    fn list_item(
        &self,
        item: &ListItem,
        busy: bool,
        columns: bool,
        look: RowLook,
        fit: &[(settings::ListColumn, f32)],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let i = match item {
            ListItem::Other => return self.other_line(p, cx).into_any_element(),
            ListItem::Empty => return self.empty_state(busy, p, cx).into_any_element(),
            ListItem::Group { ix, label, hidden } => {
                return group_header(*ix, label, *hidden, p, cx).into_any_element();
            }
            ListItem::Footer => return self.list_footer(p, cx).into_any_element(),
            ListItem::Mail(i) => *i,
        };
        let Some(m) = self.visible_messages().get(i) else {
            return div().into_any_element();
        };
        let selected = self.selected_message.as_deref() == Some(m.id.as_str())
            || self.selection.contains(&m.id);
        if columns {
            return self
                .column_row(i, m, selected, fit, p, cx)
                .into_any_element();
        }
        if self.conv_children.contains_key(&m.id) {
            let folder = self.other_folder_name(m);
            return conv_child_row(i, m, selected, look, folder, self.drag_ids(&m.id), p, cx)
                .into_any_element();
        }
        let open = self.expanded_convs.contains(&m.conversation_id);
        let count = self
            .thread_counts
            .get(&m.conversation_id)
            .copied()
            .unwrap_or(1);
        // the row shows max 4 dots
        let dots: Vec<gpui::Hsla> = m
            .categories
            .iter()
            .take(4)
            .map(|c| super::reader::category_color(c, &self.categories, p))
            .collect();
        let face = Face {
            photo: self.photos.get(&m.from_address),
            thumb: self
                .settings
                .mail
                .list_thumbs
                .then(|| self.thumbs.get(&m.id))
                .flatten(),
            scale: self.scale,
            checking: !self.selection.is_empty(),
            checked: self.selection.contains(&m.id),
            drag_ids: self.drag_ids(&m.id),
            account: self.all_inboxes_tag(&m.id),
            tint: self.rule_ink(m, p),
        };
        message_row(i, m, selected, (count, open), &dots, look, face, p, cx).into_any_element()
    }

    /// The colour of the first colour rule that fits the mail, None without one.
    /// The rules are made ready once and again only when they change.
    pub(super) fn rule_ink(&self, m: &MessageSummary, p: &Palette) -> Option<gpui::Hsla> {
        let rules = &self.settings.mail.colour_rules;
        if rules.is_empty() {
            return None;
        }
        let set = {
            let mut cache = self.colour_set.borrow_mut();
            if cache.as_ref().is_none_or(|(had, _)| had != rules) {
                let made = crate::colour_rules::ColourRules::new(rules);
                *cache = Some((rules.clone(), Rc::new(made)));
            }
            cache.as_ref().map(|(_, s)| s.clone())?
        };
        // All inboxes knows the account of each mail, else it is the open account
        let owner = self.mail_owner.get(&m.id).unwrap_or(&self.active_id);
        let dark_list = p.bg.l < 0.5;
        set.colour_of(m, owner)
            .map(|c| crate::colour_rules::hsla_of(c, dark_list))
    }

    /// All inboxes: name and colour of the account a mail comes from, else nothing.
    /// Without it you could not see if a mail was for work or private.
    fn all_inboxes_tag(&self, id: &str) -> Option<(SharedString, gpui::Hsla)> {
        if self.selected_folder.as_deref() != Some(crate::accounts::ALL_INBOXES) {
            return None;
        }
        let owner = self.mail_owner.get(id)?;
        let color = self
            .account_own_color(owner)
            .unwrap_or_else(|| fallback_account_color(owner));
        Some((SharedString::from(self.account_name_short(owner)), color))
    }

    /// like outlook: on Focused, one line for the unread mail in Other
    fn other_line(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some((n, who)) = self.other_summary.clone() else {
            return div();
        };
        let hover = p.raised;
        div().child(
            h_flex()
                .id("other-summary")
                .gap_2()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(p.border)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.focus_tab = store::Focus::Other;
                    this.reload_from_store();
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_none()
                        .text_color(p.accent)
                        .child(gpui_kit::assets::IconName::Inbox),
                )
                .child(
                    div()
                        .flex_none()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(format!("Other mails ({n})")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(p.muted)
                        .child(who.join(", ")),
                ),
        )
    }

    /// Under the last mail: load older mail, busy, or the end of the folder.
    fn list_footer(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        // no session yet: older mail can not come, the button only confused
        if self.session_starting() && self.visible_messages().is_empty() {
            return div();
        }
        // always offered in a folder: the cache first, then the server
        // (the lists that live on this computer or in an archive have nothing older there)
        let on_server =
            !(self.in_local_box() || self.in_archive() || self.in_pst() || self.in_search_folder());
        let can_load_more = on_server
            && self.search_results.is_none()
            && (self.handle.is_some() || self.messages.len() as u32 >= self.list_limit);
        let all_loaded = self
            .selected_folder
            .as_ref()
            .is_some_and(|f| self.no_older.contains(f))
            && (self.messages.len() as u32) < self.list_limit;
        if can_load_more && all_loaded {
            // the empty list says it already
            if self.visible_messages().is_empty() {
                return div();
            }
            return div().child(
                div()
                    .p_3()
                    .flex()
                    .justify_center()
                    .text_sm()
                    .text_color(p.muted)
                    .child("That is all the mail in this folder"),
            );
        }
        if can_load_more && self.fetching_older && !self.visible_messages().is_empty() {
            return div().child(
                div()
                    .p_3()
                    .flex()
                    .justify_center()
                    .child(crate::ui::busy("Loading older mail...", p)),
            );
        } else if can_load_more && !self.fetching_older {
            let days = self
                .selected_folder
                .as_deref()
                .map_or(1, |f| self.older_days(f));
            return div().child(
                div().p_3().flex().justify_center().child(
                    // a real button, with a frame and an icon
                    Button::new("load-more")
                        .icon(IconName::Download)
                        .label("Load older mail")
                        .small()
                        .outline()
                        .tooltip(older_tip(days))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_more(cx);
                            cx.notify();
                        })),
                ),
            );
        }
        div()
    }

    /// No mail to show: why, and a way out when there is no account.
    fn empty_state(&self, busy: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.no_account() {
            return div().child(self.no_account_state(p, cx));
        }
        if self.session_starting() {
            return div().child(starting_state(p, crate::docviewer::mono_font(crate::emoji_look::font_names(cx))));
        }
        if !busy
            && self.search_results.is_none()
            && let Some(why) = self.empty_why.clone()
        {
            return self.empty_why_state(&why, p, cx);
        }
        let hint: SharedString = self
            .archive_hint()
            .or_else(|| self.pst_hint())
            .or_else(|| self.search_folder_hint())
            .map_or_else(|| self.empty_hint().into(), Into::into);
        if busy {
            let out = v_flex().child(div().p_6().child(crate::ui::busy(hint, p)));
            return out.children(self.cancel_account_button(cx).map(|b| div().px_6().child(b)));
        }
        let icon = match self.selected_folder.as_deref() {
            _ if self.search_results.is_some() => IconName::Search,
            Some(crate::accounts::OUTBOX) => IconName::Send,
            Some(crate::accounts::LOCAL_DRAFTS) => IconName::Pencil,
            _ => IconName::Inbox,
        };
        // an added account that is not signed in: a way out
        super::empty_why::empty_box(icon, &hint, p).children(self.cancel_account_button(cx))
    }

    /// The column names above the wide list (reading pane below or off), like outlook.
    fn wide_header(&self, p: &Palette) -> Option<Div> {
        if self.settings.mail.reading_pane == settings::ReadingPane::Right {
            return None;
        }
        let to = self.list_shows_to();
        let head = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        Some(
            h_flex()
                .gap_3()
                // the place of the avatar and the padding of a row
                .pl(px(56.))
                .pr_4()
                .py_1()
                .border_b_1()
                .border_color(p.border)
                .child(
                    head(if to { "To" } else { "From" })
                        .w(crate::theme::spx(WIDE_NAME))
                        .flex_none(),
                )
                .child(head("Subject").flex_1())
                .child(
                    head(if to { "Sent" } else { "Received" })
                        .w(crate::theme::spx(WIDE_DATE))
                        .flex_none()
                        .text_right(),
                ),
        )
    }

    /// the browser session is still coming up, the list can only wait
    fn session_starting(&self) -> bool {
        if self.demo {
            return demo_starting();
        }
        self.search_results.is_none()
            && matches!(self.session, outlook_core::SessionState::Starting)
    }

    pub(super) fn empty_hint(&self) -> &'static str {
        use outlook_core::SessionState as S;
        if self.search_results.is_some() {
            // the server still looks: not yet a "nothing"
            if self.server_searching.is_some() {
                return "Not in the local cache. The server is still looking, its results show up here.";
            }
            if self.server_search {
                return "The server found nothing either.";
            }
            return "Nothing found in the local cache. Enter searches the server.";
        }
        // these live on this computer only, the session and the cache don't matter
        match self.selected_folder.as_deref() {
            Some(crate::accounts::OUTBOX) => {
                return "The outbox is empty. Mail that can't go out right away waits here.";
            }
            Some(crate::accounts::LOCAL_DRAFTS) => {
                return "No local drafts. When you write without a connection, the draft is kept here on this computer until it can go to Drafts.";
            }
            _ => {}
        }
        match self.session {
            _ if self.demo => "This folder is empty.",
            S::Idle => "Not signed in. Use Sign in in the status bar.",
            S::Starting => "Starting the browser login session...",
            S::NeedsSignIn => "Finish the sign-in in the browser window.",
            S::Ready { .. } if self.fetching_older => "Loading the mail of this folder...",
            // the server has no older mail either: it is really empty
            S::Ready { .. } if self.selected_folder.as_ref().is_some_and(|f| self.no_older.contains(f)) => {
                "This folder is empty."
            }
            S::Ready { .. } => "Nothing cached for this folder yet.",
            S::Failed(_) => "The session failed, see the status bar.",
        }
    }
}

/// The demo shows the start screen (the snail) in stead of its mail.
fn demo_starting() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| {
            let args: Vec<String> = std::env::args().collect();
            // only with --demo, a real run never hides its mail behind it
            args.iter().any(|a| a == "--demo") && args.iter().any(|a| a == "--demo-open=starting")
        });
    *ON
}

/// The empty list while the session starts: a turning spinner in the middle, what goes on
/// and that it takes a moment. A grey line at the top left was easy to miss.
fn starting_state(p: &Palette, mono: &'static str) -> Div {
    use gpui_kit::component::Sizable as _;
    v_flex()
        .w_full()
        .pt(px(72.))
        .pb_6()
        .px_6()
        .gap_3()
        .items_center()
        .child(
            gpui_kit::component::spinner::Spinner::new()
                .color(p.accent)
                .large(),
        )
        .child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child("Starting the browser login session"),
        )
        .child(
            div()
                .text_sm()
                .text_color(p.muted)
                .text_center()
                .child("Please wait, this takes a few seconds, on some company PCs up to a minute or two. Your mail shows up here."),
        )
        .child(super::start_anim::crawling_snail(p, mono))
}

/// One entry of the virtual list.
pub(crate) enum ListItem {
    /// the "Other mails" line on top of Focused
    Other,
    /// no mail: the hint (or the busy line)
    Empty,
    /// a day group (or sort group) header, `ix` is its first mail
    Group {
        ix: usize,
        label: String,
        hidden: bool,
    },
    /// a mail, index in the visible messages
    Mail(usize),
    /// load older mail and friends
    Footer,
}

/// The left of a row: the sender picture, or a check box while picking mails.
struct Face {
    photo: Option<std::sync::Arc<super::avatar::Pic>>,
    /// the picture attached to the mail, small, shown under the row
    thumb: Option<std::sync::Arc<gpui::Image>>,
    scale: f32,
    /// some mails are checked, all rows show their box
    checking: bool,
    checked: bool,
    /// what a drag of this row takes along
    drag_ids: Rc<[String]>,
    /// All inboxes: the account the mail is from, its name and colour
    account: Option<(SharedString, gpui::Hsla)>,
    /// the colour of a colour rule that fits this mail
    tint: Option<gpui::Hsla>,
}

/// The account of a mail in All inboxes: a dot in its colour and its short name.
fn account_tag(tag: &(SharedString, gpui::Hsla), p: &Palette) -> gpui::Div {
    h_flex()
        .flex_none()
        .max_w(crate::theme::spx(ACCOUNT_TAG_W))
        .gap_1()
        .items_center()
        .child(div().flex_none().size_2().rounded_full().bg(tag.1))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(p.muted)
                .child(tag.0.clone()),
        )
}

/// An account without its own colour: always the same one of the palette for it,
/// else all those accounts had the same grey dot.
fn fallback_account_color(account: &str) -> gpui::Hsla {
    let pal = super::ACCOUNT_PALETTE;
    let n = account
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let (_, h, s, l) = pal[n as usize % pal.len()];
    gpui::hsla(h, s, l, 1.)
}

/// a long account name gets cut here, the date stays readable
const ACCOUNT_TAG_W: f32 = 140.;

#[derive(Clone, Copy)]
struct RowLook {
    compact: bool,
    fmt: (TimeFormat, settings::DateStyle),
    /// Sent and Drafts: the To names instead of the sender
    show_to: bool,
    /// the text line under the subject (View > Message preview)
    preview: bool,
    /// reading pane below or off: one line per mail in columns, like outlook
    wide: bool,
}

/// the columns of the wide list: the name, and the date at the right
const WIDE_NAME: f32 = 220.;
const WIDE_DATE: f32 = 110.;
/// the box of an attachment picture under a row
const THUMB_W: f32 = 120.;
const THUMB_H: f32 = 64.;

// one row has this many parts, a struct for them would only move the list
#[allow(clippy::too_many_arguments)]
fn message_row(
    i: usize,
    m: &MessageSummary,
    selected: bool,
    // mails in the conversation, and if it is opened in the list
    (count, open): (usize, bool),
    dots: &[gpui::Hsla],
    look: RowLook,
    face: Face,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let who = if look.show_to && !m.to.is_empty() {
        crate::list_view::names_of(&m.to)
    } else {
        m.from.clone()
    };
    let RowLook { compact, fmt, .. } = look;
    let unread = !m.is_read;
    let mut subject_line = h_flex().gap_2().min_w_0().child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(face.tint.unwrap_or(if unread { p.accent } else { p.text }))
            .child(SharedString::from(if m.subject.is_empty() {
                "(no subject)".to_string()
            } else {
                m.subject.clone()
            })),
    );
    for color in dots.iter().take(4) {
        subject_line = subject_line.child(div().size_2().bg(*color));
    }
    if count > 1 {
        subject_line = subject_line.child(conv_count(i, &m.conversation_id, count, p, cx));
    }
    // like outlook: an @ when I am mentioned in it
    if m.mentioned {
        subject_line = subject_line.child(
            div()
                .text_color(p.accent)
                .font_weight(FontWeight::BOLD)
                .child("@"),
        );
    }
    if m.high_importance {
        subject_line = subject_line.child(
            div()
                .text_color(p.danger)
                .font_weight(FontWeight::BOLD)
                .child("!"),
        );
    }
    if m.is_draft {
        subject_line = subject_line.child(div().text_xs().text_color(p.danger).child("[Draft]"));
    }
    if m.has_attachments {
        subject_line = subject_line.child(div().text_color(p.muted).child(IconName::Paperclip));
    }
    // replied or forwarded, like the arrow outlook shows
    match m.verb {
        1 => subject_line = subject_line.child(div().text_color(p.muted).child(IconName::Reply)),
        2 => subject_line = subject_line.child(div().text_color(p.muted).child(IconName::Forward)),
        _ => {}
    }
    if m.pinned {
        subject_line = subject_line.child(div().text_color(p.accent).child(IconName::Pin));
    }
    if m.flagged {
        subject_line = subject_line.child(div().text_color(p.flag).child(IconName::Flag));
    }
    // the arrow that opens the conversation, in front of the sender
    let mut chevron = (count > 1).then(|| conv_chevron(i, &m.conversation_id, open, p, cx));
    let mut row = if look.wide {
        // From | subject and preview | date, one line
        let preview = look.preview && !m.preview.trim().is_empty();
        v_flex().pl_3().pr_4().py(px(6.)).child(
            h_flex()
                .gap_3()
                .child(
                    h_flex()
                        .w(crate::theme::spx(WIDE_NAME))
                        .flex_none()
                        .min_w_0()
                        .gap_1()
                        .children(chevron.take())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(unread, |d| d.font_weight(FontWeight::BOLD))
                                .when_some(face.tint, |d, c| d.text_color(c))
                                .child(SharedString::from(who.clone())),
                        ),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .child(subject_line.min_w_0().max_w(gpui::relative(0.6)))
                        .when(preview, |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(list_preview(&m.preview)),
                            )
                        }),
                )
                .children(face.account.as_ref().map(|t| account_tag(t, p)))
                .child(
                    div()
                        .w(crate::theme::spx(WIDE_DATE))
                        .flex_none()
                        .text_right()
                        .text_xs()
                        .text_color(p.muted)
                        .child(short_date(m.received, fmt)),
                ),
        )
    } else {
        v_flex()
            .gap_0p5()
            .pl_3()
            .pr_4()
            .py(if compact { gpui::px(4.) } else { gpui::px(8.) })
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex().min_w_0().gap_1().children(chevron.take()).child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(unread, |d| d.font_weight(FontWeight::BOLD))
                                .when_some(face.tint, |d, c| d.text_color(c))
                                .child(SharedString::from(who.clone())),
                        ),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .items_center()
                            .children(face.account.as_ref().map(|t| account_tag(t, p)))
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(short_date(m.received, fmt)),
                            ),
                    ),
            )
            .child(subject_line)
    };
    if !compact && look.preview && !look.wide {
        row = row.child(
            div()
                .text_sm()
                .text_color(p.muted)
                .truncate()
                .child(list_preview(&m.preview)),
        );
    }
    // the attached picture, small, like outlook shows it under the mail
    if let Some(img) = face.thumb.clone().filter(|_| !compact) {
        row = row.child(
            // a fixed box around it: gpui sets the ratio of the picture once it is
            // decoded, then a square one grew to 120x120 over the next mail
            div().pt_1().child(
                div()
                    .flex_none()
                    .w(px(THUMB_W))
                    .h(px(THUMB_H))
                    .overflow_hidden()
                    .child(
                        gpui::img(img)
                            .size_full()
                            .object_fit(gpui::ObjectFit::Contain)
                            .rounded_md(),
                    ),
            ),
        );
    }
    let group = SharedString::from(format!("row-{i}"));
    let check_id = m.id.clone();
    let face_size = if look.wide { 24. } else { 32. };
    let left = div()
        .relative()
        .flex_none()
        .size(px(face_size))
        .mt_0p5()
        .child(
            div()
                .absolute()
                .inset_0()
                .when(face.checking, |d| d.opacity(0.))
                .group_hover(group.clone(), |s| s.opacity(0.))
                .child(super::avatar::avatar(
                    &who, face.photo, face_size, face.scale,
                )),
        )
        .child(
            check_cell(i, check_id, face.checked, p, cx)
                .absolute()
                .inset_0()
                .when(!face.checking, |d| d.opacity(0.))
                .group_hover(group, |s| s.opacity(1.)),
        );
    let row = h_flex()
        .items_start()
        .gap_3()
        .pl_2()
        .child(left)
        .child(row.flex_1().min_w_0().pl_0());
    row_frame(i, m, selected, Frame::List, face.drag_ids, row, p, cx)
}

/// how far the mails of a opened conversation go in
pub(super) const CHILD_INDENT: f32 = 24.;

/// The small arrow in front of a conversation row: open or close it in the list.
pub(super) fn conv_chevron(
    i: usize,
    conv: &str,
    open: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let conv = conv.to_owned();
    let ink = p.text;
    div()
        .id(("conv-chevron", i))
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(p.muted)
        .hover(move |s| s.text_color(ink))
        .on_click(cx.listener(move |this, _, _, cx| {
            // only the conversation, the row under it should not open
            cx.stop_propagation();
            this.toggle_conversation(&conv, cx);
        }))
        .child(
            gpui_kit::component::Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.)),
        )
}

/// The number of mails in a conversation, a click opens or closes it like the arrow.
pub(super) fn conv_count(
    i: usize,
    conv: &str,
    count: usize,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let conv = conv.to_owned();
    let hover = p.raised;
    div()
        .id(("conv-count", i))
        .flex_none()
        .px_1()
        .text_xs()
        .text_color(p.muted)
        .border_1()
        .border_color(p.border)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_conversation(&conv, cx);
        }))
        .child(count.to_string())
}

/// One mail under a opened conversation in the normal list: smaller and indented, with
/// sender, folder when it is a other one, date and size.
#[allow(clippy::too_many_arguments)]
fn conv_child_row(
    i: usize,
    m: &MessageSummary,
    selected: bool,
    look: RowLook,
    folder: Option<String>,
    drag_ids: Rc<[String]>,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let unread = !m.is_read;
    let who = if look.show_to && !m.to.is_empty() {
        crate::list_view::names_of(&m.to)
    } else {
        m.from.clone()
    };
    // past the avatar column (pl_2, picture, gap) and then one step further in
    let row = h_flex()
        .items_center()
        .gap_2()
        .pl(px(8. + 32. + 12. + CHILD_INDENT))
        .pr_4()
        .py(px(3.))
        .text_sm()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if unread { p.accent } else { p.text })
                .when(unread, |d| d.font_weight(FontWeight::BOLD))
                .child(SharedString::from(who)),
        )
        .when_some(folder, |d, f| {
            d.child(
                div()
                    .flex_none()
                    .max_w(crate::theme::spx(120.))
                    .truncate()
                    .text_xs()
                    .text_color(p.muted)
                    .child(SharedString::from(f)),
            )
        })
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(p.muted)
                .child(short_date(m.received, look.fmt)),
        )
        .child(
            div()
                .flex_none()
                .w(crate::theme::spx(56.))
                .text_right()
                .text_xs()
                .text_color(p.muted)
                .child(super::list_columns::size_label(m.size)),
        );
    row_frame(i, m, selected, Frame::Child, drag_ids, row, p, cx)
}

/// The check box that picks a mail without opening it.
pub(super) fn check_cell(
    i: usize,
    id: String,
    checked: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> gpui::Stateful<Div> {
    div()
        .id(("check", i))
        .flex()
        .items_center()
        .justify_center()
        .on_click(cx.listener(move |this, _, _, cx| {
            // the box only picks, it does not open the mail
            cx.stop_propagation();
            this.toggle_check(id.clone());
            cx.notify();
        }))
        .child(
            div()
                .size(px(18.))
                .border_1()
                .rounded_sm()
                .border_color(if checked { p.accent } else { p.muted })
                .when(checked, |d| d.bg(p.accent).text_color(p.on_accent))
                .bg(if checked { p.accent } else { p.surface })
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .when(checked, |d| d.child(IconName::Check)),
        )
}

/// How a row sits in the list: a column row, a normal row or a small mail under a
/// opened conversation (no hover buttons, they do not fit on it).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Frame {
    Columns,
    List,
    Child,
}

/// What every mail row does, in both list views: click, double click, drag to a
/// folder, right click menu, unread bar and selected color. The columns view has a
/// thin line under each row and its own hover buttons in the cells.
#[allow(clippy::too_many_arguments)]
pub(super) fn row_frame(
    i: usize,
    m: &MessageSummary,
    selected: bool,
    frame: Frame,
    drag_ids: Rc<[String]>,
    content: impl IntoElement,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let id = m.id.clone();
    let menu_id = id.clone();
    let tab_id = id.clone();
    let unread = !m.is_read;
    let hover = p.raised;
    let group = SharedString::from(format!("row-{i}"));
    let this = cx.entity().downgrade();
    let drag_shell = this.clone();
    let columns = frame == Frame::Columns;
    let dragged = super::drag::DraggedMails {
        ids: drag_ids,
        label: if m.subject.is_empty() {
            "(no subject)".to_owned()
        } else {
            m.subject.clone()
        },
    };
    div()
        .id(("msg", i))
        .group(group)
        // drag onto a folder to move it there
        .on_drag(dragged, move |d, _, _, cx| {
            let _ = drag_shell.update(cx, |s, cx| {
                s.rows_dragged.set(true);
                cx.notify();
            });
            let text = if d.ids.len() > 1 {
                format!("{} messages", d.ids.len())
            } else {
                d.label.clone()
            };
            cx.new(|_| super::drag::DragLabel(text))
        })
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, _, _, cx| {
                // "Open in new tab" of the menu puts this one back in the open tab
                this.mail_tabs.before_menu = this.selected_message.clone();
                // right click on a mail outside the picked ones works on that one mail
                if !this.selection.contains(&menu_id) {
                    this.selection.clear();
                    this.click_message(menu_id.clone(), false, false, cx);
                }
                cx.notify();
            }),
        )
        // middle click: the mail in a new tab, the open one stays in its tab
        .on_mouse_down(
            gpui::MouseButton::Middle,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let keep = this.selected_message.clone();
                this.open_in_new_tab(tab_id.clone(), keep, cx);
            }),
        )
        // the bar is its own div: as border it gave its colour also to the line under
        // the row, a unread mail had a accent line under it
        .pl(px(UNREAD_BAR))
        .border_b_1()
        .border_color(if columns {
            p.border
        } else {
            gpui::transparent_black()
        })
        .when(selected, |d| d.bg(p.selected))
        .cursor_pointer()
        // no hover colour on the open mail: hover wins over the selected colour, so the
        // row only lit up when the mouse went away, it looked like a delay
        .when(!selected, |d| d.hover(move |s| s.bg(hover)))
        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
            let mods = ev.modifiers();
            // a double click opens the mail in its own window, like outlook
            if ev.click_count() >= 2 && !mods.control && !mods.shift {
                this.open_mail_window(id.clone(), cx);
                return;
            }
            this.click_message(id.clone(), mods.control || mods.platform, mods.shift, cx);
            window.focus(&this.focus, cx);
            cx.notify();
        }))
        .relative()
        .when(unread, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(UNREAD_BAR))
                    .bg(p.accent),
            )
        })
        .child(content)
        .when(frame == Frame::List, |d| d.child(hover_strip(i, m, p, cx)))
        .context_menu(move |menu, window, cx| super::row_menu::row_menu(menu, &this, window, cx))
}

/// Like outlook: on the row under the mouse a few buttons at its right end, they work on
/// that mail without opening it. A flagged mail keeps its flag button in view.
fn hover_strip(
    i: usize,
    m: &MessageSummary,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let group = SharedString::from(format!("row-{i}"));
    let (read, flagged) = (m.is_read, m.flagged);
    let button = |key: &'static str, icon: IconName, tip: &'static str, color| {
        div()
            .id((key, i))
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .text_color(color)
            .cursor_pointer()
            .hover(|s| s.bg(p.raised))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .child(gpui_kit::component::Icon::new(icon).size(px(15.)))
    };
    let (id_r, id_f, id_d) = (m.id.clone(), m.id.clone(), m.id.clone());
    h_flex()
        .absolute()
        // left of the scrollbar, it lies over the list and took the click on delete
        .right(px(super::list_columns::SCROLL_GAP))
        .top_1()
        .gap_0p5()
        .p_0p5()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
        // hidden, not only see-through: an invisible button still took the click of
        // whoever clicked the time of a row
        .invisible()
        .group_hover(group, |s| s.visible())
        .child(
            button(
                "row-read",
                if read {
                    IconName::Mail
                } else {
                    IconName::MailOpen
                },
                if read {
                    "Mark as unread"
                } else {
                    "Mark as read"
                },
                p.muted,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_read(&id_r, !read, cx);
                cx.notify();
            })),
        )
        .child(
            button(
                "row-flag",
                IconName::Flag,
                if flagged { "Clear flag" } else { "Flag" },
                if flagged { p.flag } else { p.muted },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_flag_of(id_f.clone(), cx);
                cx.notify();
            })),
        )
        .child(
            button("row-delete", IconName::Trash, "Delete", p.muted).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_message_id(id_d.clone(), None, cx);
                    cx.notify();
                },
            )),
        )
}

/// The group a mail falls in by its date: Today, Yesterday, a day this week, Last week,
/// then the month.
pub(crate) fn date_group(unix: i64, today: chrono::NaiveDate) -> String {
    let Some(day) = DateTime::from_timestamp(unix, 0).map(|t| t.with_timezone(&Local).date_naive())
    else {
        return "Older".into();
    };
    let days = (today - day).num_days();
    let monday = today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday()));
    match days {
        d if d <= 0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if day >= monday => day.format("%A").to_string(),
        _ if day >= monday - chrono::Duration::days(7) => "Last week".into(),
        _ if day.year() == today.year() => day.format("%B").to_string(),
        _ => day.format("%B %Y").to_string(),
    }
}

fn group_header(
    i: usize,
    label: &str,
    hidden: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let key = label.to_owned();
    let hover = p.raised;
    h_flex()
        .id(("group", i))
        // full width, else the line and the colour stopped after the label
        .w_full()
        .gap_2()
        .px_3()
        .py_1()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .bg(p.surface)
        .border_b_1()
        .border_color(p.border)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.collapsed_groups.remove(&key) {
                this.collapsed_groups.insert(key.clone());
            }
            cx.notify();
        }))
        .child(div().text_color(p.muted).child(if hidden {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        }))
        .child(label.to_owned())
}

/// The width of the unread bar at the left of a row.
pub(super) const UNREAD_BAR: f32 = 4.;

/// Day, date and time like the Received column of outlook: "Tue 01/12/2026 15:15".
pub(crate) fn full_date(unix: i64, fmt: TimeFormat, style: settings::DateStyle) -> String {
    if unix == 0 {
        return String::new();
    }
    let Some(utc) = DateTime::from_timestamp(unix, 0) else {
        return String::new();
    };
    let t = utc.with_timezone(&Local);
    let day = format!("{} {}", t.format("%a"), t.format(style.pattern()));
    let time = match fmt {
        TimeFormat::H24 => t.format("%H:%M"),
        TimeFormat::H12 => t.format("%-I:%M %p"),
    };
    format!("{day} {time}")
}

/// Today: time. This year: day and month. Older: full date.
pub(crate) fn short_date(unix: i64, (fmt, style): (TimeFormat, settings::DateStyle)) -> String {
    let Some(utc) = DateTime::from_timestamp(unix, 0) else {
        return String::new();
    };
    if unix == 0 {
        return String::new();
    }
    let t = utc.with_timezone(&Local);
    let now = Local::now();
    if t.date_naive() == now.date_naive() {
        match fmt {
            TimeFormat::H24 => t.format("%H:%M").to_string(),
            TimeFormat::H12 => t.format("%-I:%M %p").to_string(),
        }
    } else if t.year() == now.year() {
        t.format(style.short_pattern()).to_string()
    } else {
        t.format(style.pattern()).to_string()
    }
}

/// One line for the list: whitespace collapsed, cut with an ellipsis. Full text is in the reader.
pub(super) fn list_preview(text: &str) -> SharedString {
    const MAX: usize = 140;
    // the lines of a table drawn as text are no text, they also glued the cells
    // together ("HARBOUR WEEKLYIssue 48")
    let flat = super::preview_text::strip_marks(text)
        .split(|c: char| c.is_whitespace() || super::boxtext::is_box_line(c))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= MAX {
        return flat.into();
    }
    let cut: String = flat.chars().take(MAX).collect();
    format!("{}…", cut.trim_end()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_without_colour_keeps_the_same_dot() {
        let a = super::fallback_account_color("a1796229255512");
        assert_eq!(a, super::fallback_account_color("a1796229255512"));
        assert!(a.a > 0.99);
    }

    #[test]
    fn table_cells_in_a_preview_stay_apart() {
        assert_eq!(
            list_preview("HARBOUR WEEKLY\u{2502}Issue 48\n\u{2500}\u{2500}\u{253c}\u{2500}\nNews")
                .as_ref(),
            "HARBOUR WEEKLY Issue 48 News"
        );
    }

    #[test]
    fn preview_is_one_short_line() {
        assert_eq!(
            list_preview("Hello,\n\n  see\tbelow").as_ref(),
            "Hello, see below"
        );
        let long = list_preview(&"woord ".repeat(100));
        assert!(long.chars().count() <= 141 && long.ends_with('…'));
    }

    #[test]
    fn date_groups() {
        use chrono::TimeZone as _;
        // saturday 28 november 2026
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let at = |y, m, d| {
            Local
                .with_ymd_and_hms(y, m, d, 12, 0, 0)
                .unwrap()
                .timestamp()
        };
        assert_eq!(date_group(at(2026, 11, 28), today), "Today");
        assert_eq!(date_group(at(2026, 11, 27), today), "Yesterday");
        assert_eq!(date_group(at(2026, 11, 24), today), "Tuesday");
        assert_eq!(date_group(at(2026, 11, 18), today), "Last week");
        assert_eq!(date_group(at(2026, 10, 3), today), "October");
        assert_eq!(date_group(at(2025, 10, 3), today), "October 2025");
    }

    #[test]
    fn dates() {
        let look = |style| (TimeFormat::H24, style);
        assert_eq!(short_date(0, look(settings::DateStyle::Names)), "");
        let old = DateTime::parse_from_rfc3339("2010-04-19T12:00:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(short_date(old, look(settings::DateStyle::Names)), "19 Apr 2010");
        assert_eq!(short_date(old, look(settings::DateStyle::Us)), "04/19/2010");
        // this year without the year, but in the same order
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        let short = |s: settings::DateStyle| day.format(s.short_pattern()).to_string();
        assert_eq!(short(settings::DateStyle::Names), "Tue 15 Dec");
        assert_eq!(short(settings::DateStyle::Numbers), "Tue 15/12");
        assert_eq!(short(settings::DateStyle::Us), "Tue 12/15");
        assert_eq!(short(settings::DateStyle::Iso), "Tue 12-15");
    }
}

/// what the next "Load older mail" gets, so a longer wait is no surprise
fn older_tip(days: u32) -> String {
    match days {
        1 => "Get up to one more day of mail of this folder from the server".to_owned(),
        d => format!("Get up to {d} more days of mail of this folder from the server"),
    }
}
