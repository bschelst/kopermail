// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Message list: sender and date, subject with flag and attachment marks, one preview line.

mod rows;
mod empty;
mod dates;

use lang::{tr, trc};
use rows::{Face, RowLook, conv_child_row, fallback_account_color, message_row};
pub(super) use rows::{Frame, check_cell, conv_chevron, conv_count, row_frame};
use empty::demo_starting;
pub(crate) use dates::{date_group, full_date, short_date};
use dates::group_header;
pub(super) use dates::list_preview;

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
        if self.selected_folder.as_deref() != Some(crate::accounts::ALL_INBOXES) {
            return super::conv::other_folder(m, self.selected_folder.as_deref(), &self.folders);
        }
        // all inboxes: the folders of the account of the mail, a inbox needs no name
        let Some(owner) = self.other_owner(&m.id) else {
            return super::conv::other_folder(m, self.inbox_id.as_deref(), &self.folders);
        };
        let o = self.others.iter().find(|o| o.id == owner)?;
        let inbox = o.ranks.iter().find(|(_, r)| **r == 0).map(|(id, _)| id.as_str());
        super::conv::other_folder(m, inbox, &o.folders)
    }

    pub(super) fn list_title(&self) -> String {
        match &self.search_results {
            Some(r) => tr!("Search results ({n})", n = r.len()),
            None if self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES) => {
                self.combined_title()
            }
            None if self.selected_folder.as_deref() == Some(crate::accounts::OUTBOX) => {
                tr!("Local outbox").into()
            }
            None if self.selected_folder.as_deref() == Some(crate::accounts::LOCAL_DRAFTS) => {
                tr!("Local drafts").into()
            }
            None if self.new_senders_open() => tr!("New senders").into(),
            None if self.in_search_folder() => self
                .search_folder_title()
                .unwrap_or_else(|| tr!("Search folder").into()),
            None => self
                .selected_folder
                .as_ref()
                .and_then(|id| self.folders.iter().find(|f| &f.id == id))
                .map(|f| f.name.clone())
                .unwrap_or_else(|| tr!("Mail").into()),
        }
    }

    pub(super) fn message_pane(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let list_keys = self.key_pane == super::key_pane::KeyPane::List;
        let p = &super::key_pane::list_palette(list_keys, &p.area(::settings::ThemeArea::List));
        let list = self.visible_messages();
        let busy = self.older_on_its_way()
            || (self.in_archive() && self.archive.list_loading)
            || (self.in_pst() && self.pst.list_loading)
            || (self.in_search_folder() && self.search_folders.loading);
        let look = RowLook {
            compact: self.settings.appearance.compact,
            fmt: self.settings.regional.day_and_time(),
            show_to: self.list_shows_to(),
            preview: self.settings.mail.list_preview,
            wide: self.settings.mail.reading_pane != settings::ReadingPane::Right,
            arrow_slot: self.thread_counts.values().any(|&n| n > 1),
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
                Some(item) => {
                    // the photo is asked by the row self, so also far down in the list
                    let asked = row_face(item, this.visible_messages(), look.show_to);
                    if let Some(a) = asked.map(str::to_owned) {
                        this.want_row_photo(&a, cx);
                    }
                    this.list_item(item, busy, columns, look, &row_fit, &pal, cx)
                }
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
        // first the count: with less picked than shown it is no walk over 5000 mails
        let all_checked = !list.is_empty()
            && self.selection.len() >= list.len()
            && list.iter().all(|m| self.selection.contains(&m.id));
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
                .child(tab("tab-focused", tr!("Focused"), store::Focus::Focused, cx))
                .child(tab("tab-other", trc!("inbox|Other"), store::Focus::Other, cx))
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

    /// Shift+F10 and the menu key: the right click menu of the picked mail, for who works
    /// without a mouse. It is a right click on the middle of its row, so it is the very
    /// same menu with the same checks
    pub(crate) fn row_menu_by_key(&self, window: &mut gpui::Window) {
        let Some(id) = self.selected_message.as_deref() else {
            return;
        };
        let Some(msg_ix) = self.visible_messages().iter().position(|m| m.id == id) else {
            return;
        };
        self.reveal_in_list(msg_ix);
        let columns = self.settings.list_columns.layout == settings::ListLayout::Columns;
        let items = self.list_items(columns, self.list_shows_to());
        let Some(at) = items.iter().position(|it| matches!(it, ListItem::Mail(i) if *i == msg_ix)) else {
            return;
        };
        let state = self.list_state.clone();
        // two frames on: the scroll above is drawn then, and no entity is busy (a right
        // click from inside a update of the shell would update it a second time)
        // without a refresh there comes no next frame after a key that changed nothing
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| right_click_row(&state, at, window, cx));
            window.refresh();
        });
        window.refresh();
    }

    /// The mails that have a row now, as places in `visible_messages`. The ones in a
    /// collapsed group are left out, picking a range may never take what is not seen
    pub(crate) fn shown_rows(&self) -> Vec<usize> {
        let columns = self.settings.list_columns.layout == settings::ListLayout::Columns;
        self.list_items(columns, self.list_shows_to())
            .into_iter()
            .filter_map(|it| match it {
                ListItem::Mail(i) => Some(i),
                _ => None,
            })
            .collect()
    }

    /// The entries of the list in order: the Other line, day groups, mails, the end.
    fn list_items(&self, columns: bool, show_to: bool) -> Vec<ListItem> {
        // --demo --demo-open=starting: only the start screen, for screenshots of it
        if demo_starting() {
            return vec![ListItem::Empty];
        }
        let list = self.visible_messages();
        let mut items = Vec::with_capacity(list.len() + 8);
        // an empty Focused says it in the middle, with a button: not twice
        let said = list.is_empty() && matches!(self.empty_why, Some(super::empty_why::EmptyWhy::OtherTab { .. }));
        if self.search_results.is_none() && self.has_new_senders() {
            items.push(ListItem::NewSenders);
        }
        if self.other_summary.is_some() && !said {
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
        std::mem::discriminant(&self.focus_tab).hash(&mut scope);
        self.new_senders_open().hash(&mut scope);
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

    /// Is a older mail of the conversation of this row open, one without a row of its own
    /// (from the panel under the mail)? Then no row at all was marked.
    fn holds_open_mail(&self, i: usize, m: &MessageSummary) -> bool {
        // first the cheap question, only a few rows go on to the one over the hole list
        crate::list_view::in_thread_with(m, &self.thread, self.selected_message.as_deref())
            && self.open_row() == Some(i)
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
            ListItem::NewSenders => return self.new_senders_line(p, cx).into_any_element(),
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
            || self.selection.contains(&m.id)
            || self.holds_open_mail(i, m);
        if columns {
            return self
                .column_row(i, m, selected, fit, p, cx)
                .into_any_element();
        }
        let photo = crate::list_view::face_address(m, look.show_to).and_then(|a| self.photos.get(a));
        if self.conv_children.contains_key(&m.id) {
            let folder = self.other_folder_name(m);
            let face = (photo, self.scale);
            return conv_child_row(i, m, selected, look, folder, face, self.drag_ids(&m.id), p, cx)
                .into_any_element();
        }
        let key = self.conv_key(m);
        let key: &str = &key;
        let open = self.expanded_convs.contains(key);
        let count = self.thread_counts.get(key).copied().unwrap_or(1);
        // the row shows max 4 dots
        let dots: Vec<gpui::Hsla> = m
            .categories
            .iter()
            .take(4)
            .map(|c| super::reader::category_color(c, &self.categories, p))
            .collect();
        let face = Face {
            photo,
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
            twin: self.twin_tip(&m.id),
            tint: self.rule_ink(m, p),
        };
        message_row(i, m, selected, (count, open, key), &dots, look, face, p, cx).into_any_element()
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
        let owner = self.account_of_mail(&m.id);
        let dark_list = p.bg.l < 0.5;
        set.colour_of(m, &owner)
            .map(|c| crate::colour_rules::hsla_of(c, dark_list))
    }

    /// All inboxes: name and colour of the account a mail comes from, else nothing.
    /// Without it you could not see if a mail was for work or private.
    fn all_inboxes_tag(&self, id: &str) -> Option<(SharedString, gpui::Hsla)> {
        if self.selected_folder.as_deref() != Some(crate::accounts::ALL_INBOXES) {
            return None;
        }
        let owner = &self.account_of_mail(id);
        Some((SharedString::from(self.account_name_short(owner)), self.account_mark_color(owner)))
    }

    /// The colour a account is marked with: its own one, else always the same of the palette.
    pub(crate) fn account_mark_color(&self, account: &str) -> gpui::Hsla {
        self.account_own_color(account).unwrap_or_else(|| fallback_account_color(account))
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
                        .child(tr!("Other mails ({n})", n = n)),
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
        let can_load_more = self.can_load_more();
        let oldest = self.oldest_on_top();
        let busy = if oldest { self.oldest_on_its_way() } else { self.older_on_its_way() };
        if can_load_more && self.all_loaded() {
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
                    .child(tr!("That is all the mail in this folder")),
            );
        }
        if can_load_more && busy && !self.visible_messages().is_empty() {
            return div().child(
                div()
                    .p_3()
                    .flex()
                    .justify_center()
                    .child(crate::ui::busy(
                        if oldest { tr!("Loading the oldest mail...") } else { tr!("Loading older mail...") },
                        p,
                    )),
            );
        }
        // the empty list has it next to its own button
        if self.visible_messages().is_empty() && self.empty_why.is_some() {
            return div();
        }
        div().children(
            self.older_button(cx).map(|b| div().p_3().flex().justify_center().child(b.outline())),
        )
    }

    /// Can this list get more mail from the cache or the server.
    fn can_load_more(&self) -> bool {
        // always offered in a folder: the cache first, then the server
        // (the lists that live on this computer or in an archive have nothing older there)
        let on_server =
            !(self.in_local_box() || self.in_archive() || self.in_pst() || self.in_search_folder());
        on_server
            && self.search_results.is_none()
            // older mail is never of a new sender
            && !self.new_senders_open()
            && (self.handle.is_some() || self.rows_read() as u32 >= self.list_limit)
    }

    /// All mail of the folder is in the list.
    fn all_loaded(&self) -> bool {
        let at_end = if self.oldest_on_top() {
            self.folder_is_whole()
        } else {
            self.selected_folder.as_ref().is_some_and(|f| self.no_older.contains(f))
        };
        at_end && (self.rows_read() as u32) < self.list_limit
    }

    /// "Load older mail", None when there is nothing to get or it is on its way.
    pub(super) fn older_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let oldest = self.oldest_on_top();
        let busy = if oldest { self.oldest_on_its_way() } else { self.older_on_its_way() };
        if !self.can_load_more() || self.all_loaded() || busy || self.no_account() {
            return None;
        }
        let days = self.selected_folder.as_deref().map_or(1, |f| self.older_days(f));
        Some(
            Button::new("load-more")
                .icon(IconName::Download)
                .label(if oldest { tr!("Load newer mail") } else { tr!("Load older mail") })
                .small()
                .tooltip(if oldest { tr!("The next 100 mails after these").into() } else { older_tip(days) })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.load_more(cx);
                    cx.notify();
                })),
        )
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
                    head(if to { tr!("To") } else { tr!("From") })
                        .w(crate::theme::spx(WIDE_NAME))
                        .flex_none(),
                )
                .child(head(tr!("Subject")).flex_1())
                .child(
                    head(if to { trc!("date|Sent") } else { tr!("Received") })
                        .w(crate::theme::spx(WIDE_DATE))
                        .flex_none()
                        .text_right(),
                ),
        )
    }
}

/// The address whose photo an entry of the list needs, None for the headers and for a
/// row that shows who it went to.
fn row_face<'a>(item: &ListItem, list: &'a [MessageSummary], show_to: bool) -> Option<&'a str> {
    let ListItem::Mail(i) = item else {
        return None;
    };
    crate::list_view::face_address(list.get(*i)?, show_to)
}

/// One entry of the virtual list.
pub(crate) enum ListItem {
    /// the "Other mails" line on top of Focused
    Other,
    /// who mailed for the first time, on top of the inbox
    NewSenders,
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

/// a long account name gets cut here, the date stays readable
const ACCOUNT_TAG_W: f32 = 140.;

/// the columns of the wide list: the name, and the date at the right
const WIDE_NAME: f32 = 220.;
const WIDE_DATE: f32 = 110.;
/// the box of an attachment picture under a row
const THUMB_W: f32 = 120.;
const THUMB_H: f32 = 64.;

/// how far the mails of a opened conversation go in
pub(super) const CHILD_INDENT: f32 = 24.;

/// the room of the conversation arrow before a name: the 16 px arrow and the gap_1
pub(super) const ARROW_SLOT: f32 = 20.;

/// The width of the unread bar at the left of a row.
pub(super) const UNREAD_BAR: f32 = 4.;


/// A right click on the middle of list row `at`, for Shift+F10.
fn right_click_row(state: &gpui::ListState, at: usize, window: &mut gpui::Window, cx: &mut gpui::App) {
    let Some(b) = state.bounds_for_item(at) else {
        return;
    };
    let position = gpui::point(b.origin.x + b.size.width / 3., b.origin.y + b.size.height / 2.);
    let down = gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position,
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    let up = gpui::MouseUpEvent {
        button: gpui::MouseButton::Right,
        position,
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
    };
    window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
    window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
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
    fn a_row_far_down_asks_its_own_photo() {
        let list: Vec<MessageSummary> = (0..200)
            .map(|n| MessageSummary {
                from: format!("Person {n}"),
                from_address: format!("p{n}@example.com"),
                to: "Bob <bob@example.com>".into(),
                ..Default::default()
            })
            .collect();
        // before only the first 60 mails got one
        assert_eq!(row_face(&ListItem::Mail(150), &list, false), Some("p150@example.com"));
        assert_eq!(row_face(&ListItem::Mail(150), &list, true), None);
        assert_eq!(row_face(&ListItem::Mail(200), &list, false), None);
        assert_eq!(row_face(&ListItem::Footer, &list, false), None);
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
        1 => tr!("Get up to one more day of mail of this folder from the server").to_owned(),
        d => tr!("Get up to {days} more days of mail of this folder from the server", days = d),
    }
}
