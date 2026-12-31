// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Search over everything, like the search box of outlook: mail stays in the list as it
//! was, people, meetings, tasks and files show in a panel under the box. All from what
//! is in memory and the cache, so it answers while typing and asks no server.

use lang::tr;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// hits shown per kind
const PER_KIND: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Hit {
    Person {
        id: String,
        name: String,
        detail: String,
    },
    Event {
        id: String,
        subject: String,
        start: i64,
    },
    Task {
        list: String,
        title: String,
        done: bool,
    },
    File {
        key: usize,
        name: String,
        by: String,
    },
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct GlobalHits {
    pub query: String,
    pub hits: Vec<Hit>,
    /// closed with its x: hidden until the text changes
    pub hidden: bool,
}

fn has(text: &str, q: &str) -> bool {
    text.to_lowercase().contains(q)
}

impl Shell {
    /// The hits outside the mail for `text` (lower case match on names, subjects...).
    pub(crate) fn global_search(&mut self, text: &str) {
        let q = text.trim().to_lowercase();
        if q.chars().count() < 2 {
            self.global = None;
            return;
        }
        let mut hits = Vec::new();
        hits.extend(
            self.people
                .list
                .iter()
                .filter(|c| {
                    has(&c.display_name, &q)
                        || has(&c.company, &q)
                        || c.emails.iter().any(|e| has(e, &q))
                })
                .take(PER_KIND)
                .map(|c| Hit::Person {
                    id: c.id.clone(),
                    name: c.display_name.clone(),
                    detail: c
                        .emails
                        .first()
                        .cloned()
                        .unwrap_or_else(|| c.company.clone()),
                }),
        );
        // the events of every week in the cache, not only the one on screen; the one
        // nearest to now first
        let now = chrono::Utc::now().timestamp();
        let mut events: Vec<&mail::calendar::Event> = self
            .cal
            .all
            .iter()
            .chain(
                self.cal
                    .cache
                    .iter()
                    .flat_map(|(_, c)| c.ranges.iter().flat_map(|(_, _, ev)| ev.iter())),
            )
            .filter(|e| has(&e.subject, &q) || has(&e.location, &q) || has(&e.organizer, &q))
            .collect();
        events.sort_by_key(|e| (e.start - now).abs());
        events.dedup_by(|a, b| a.id == b.id);
        let mut seen = std::collections::HashSet::new();
        hits.extend(
            events
                .into_iter()
                .filter(|e| seen.insert(e.id.clone()))
                .take(PER_KIND)
                .map(|e| Hit::Event {
                    id: e.id.clone(),
                    subject: e.subject.clone(),
                    start: e.start,
                }),
        );
        hits.extend(
            self.todo
                .tasks
                .iter()
                .flat_map(|(list, tasks)| tasks.iter().map(move |t| (list, t)))
                .filter(|(_, t)| has(&t.title, &q))
                .take(PER_KIND)
                .map(|(list, t)| Hit::Task {
                    list: list.clone(),
                    title: t.title.clone(),
                    done: t.done,
                }),
        );
        hits.extend(
            self.drive
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| has(&f.name, &q))
                .take(PER_KIND)
                .map(|(key, f)| Hit::File {
                    key,
                    name: f.name.clone(),
                    by: f.by.clone(),
                }),
        );
        self.global = Some(GlobalHits {
            query: q,
            hits,
            hidden: false,
        });
    }

    fn open_hit(&mut self, hit: Hit, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(g) = self.global.as_mut() {
            g.hidden = true;
        }
        match hit {
            Hit::Person { id, .. } => {
                self.open_people(window, cx);
                self.people.open = Some(id);
            }
            Hit::Event { id, start, .. } => {
                self.open_calendar(cx);
                if let Some(t) = chrono::DateTime::from_timestamp(start, 0) {
                    self.cal.anchor = Some(t.with_timezone(&chrono::Local).date_naive());
                }
                self.cal.form = None;
                self.cal.open = Some(id);
                self.load_calendar(false, cx);
            }
            Hit::Task { list, .. } => {
                self.open_todo(window, cx);
                self.todo.sel = Some(crate::todo::TodoSel::List(list));
            }
            Hit::File { key, .. } => {
                if let Some(f) = self.drive.files.get(key).cloned() {
                    self.drive_fetch(f, false, cx);
                }
            }
        }
        cx.notify();
    }

    /// The panel under the search box, None when there is nothing to show.
    pub(crate) fn global_panel(
        &self,
        p: &Palette,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let g = self.global.as_ref().filter(|g| !g.hidden)?;
        // without other hits only the AI row, and only while the box has the focus
        let focused = gpui::Focusable::focus_handle(self.search.read(cx), cx).is_focused(window);
        let ai_row = self.search_ai_row(p, cx);
        if g.hits.is_empty() && !(focused && ai_row.is_some()) {
            return None;
        }
        let fmt = self.settings.regional.day_and_time();
        let hover = p.raised;
        let mut list = v_flex().py_1();
        let mut last_kind = "";
        for (i, hit) in g.hits.iter().enumerate() {
            let (kind, icon, title, detail) = match hit {
                Hit::Person { name, detail, .. } => {
                    (tr!("People"), IconName::User, name.clone(), detail.clone())
                }
                Hit::Event { subject, start, .. } => (
                    tr!("Calendar"),
                    IconName::Calendar,
                    subject.clone(),
                    crate::views::list::short_date(*start, fmt),
                ),
                Hit::Task { title, done, .. } => (
                    tr!("Tasks"),
                    IconName::SquareCheck,
                    title.clone(),
                    if *done { tr!("Done").into() } else { String::new() },
                ),
                Hit::File { name, by, .. } => {
                    (tr!("Files"), IconName::FileText, name.clone(), by.clone())
                }
            };
            if kind != last_kind {
                last_kind = kind;
                list = list.child(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.muted)
                        .child(kind),
                );
            }
            let hit = hit.clone();
            list = list.child(
                h_flex()
                    .id(("global-hit", i))
                    .gap_3()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_hit(hit.clone(), window, cx)
                    }))
                    .child(div().flex_none().text_color(p.accent).child(icon))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(title))
                    .child(
                        div()
                            .flex_none()
                            .max_w(crate::theme::spx(180.))
                            .truncate()
                            .text_xs()
                            .text_color(p.muted)
                            .child(detail),
                    ),
            );
        }
        let found = !g.hits.is_empty();
        let panel = v_flex()
            .w(crate::theme::spx(520.))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .shadow_lg()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px_3()
                    .pt_2()
                    .child(
                        div().text_xs().text_color(p.muted).child(if found {
                            tr!("Also found (mail is in the list)")
                        } else {
                            tr!("Mail is in the list")
                        }),
                    )
                    .child(
                        Button::new("global-close")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(g) = this.global.as_mut() {
                                    g.hidden = true;
                                }
                                cx.notify();
                            })),
                    ),
            )
            // more hits scroll, the AI row stays at the bottom
            .child(
                div()
                    .id("global-search")
                    .max_h(px(380.))
                    .overflow_y_scroll()
                    .child(list),
            )
            .children(ai_row);
        // under the search box, in the middle like the box itself
        Some(
            div()
                .absolute()
                .top(crate::theme::spx(crate::views::shell::TOP_BAR_H))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_ignores_case() {
        assert!(has("Weekly Team Call", "team"));
        assert!(!has("Weekly", "month"));
    }
}
