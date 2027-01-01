// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The dav calendars in the calendar view: their events for the range on screen (series
//! unfolded), their rows under "Other calendars" with colour and on/off, and the pick of
//! the calendar a new event goes in.

use lang::tr;
use dav::ical::Occurrence;
use gpui::{
    Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::calendar::{Attendee, AttendeeKind, Event, EventKind, Response, ShowAs};

use super::{ItemRef, coll_id, short_hash};
use crate::state::Shell;
use crate::theme::Palette;

/// the most events of dav calendars in one range, a broken series can not fill memory
const MAX_EVENTS: usize = 5000;
/// "Other calendars" grows to this before it scrolls
const LIST_MAX_H: f32 = 260.;

/// A dav calendar as the side pane shows it.
#[derive(Debug, Clone)]
pub(crate) struct DavCal {
    pub id: String,
    pub name: String,
    pub can_write: bool,
    pub account: String,
}

/// The zone of this pc, for times without one; utc when it can not be found.
pub(crate) fn local_tz() -> chrono_tz::Tz {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|z| z.parse().ok())
        .unwrap_or(chrono_tz::UTC)
}

/// The key of an object: its collection and href.
pub(crate) fn item_key(coll: &str, href: &str) -> String {
    short_hash(&format!("{coll}\n{href}"))
}

/// "dav:<key>:<start>" or "dav:<key>:series" -> (key, start of the occurrence)
pub(crate) fn parse_event_id(id: &str) -> Option<(&str, Option<i64>)> {
    let rest = id.strip_prefix(super::PREFIX)?;
    let (key, tail) = rest.split_once(':')?;
    Some((key, tail.parse().ok()))
}

fn response_of(partstat: &str) -> Response {
    match partstat {
        "ACCEPTED" => Response::Accepted,
        "DECLINED" => Response::Declined,
        "TENTATIVE" => Response::TentativelyAccepted,
        "NEEDS-ACTION" => Response::NotResponded,
        _ => Response::None,
    }
}

/// An occurrence as an event of the app.
pub(crate) fn event_of(o: &Occurrence, key: &str, cal_id: &str) -> Event {
    let i = &o.info;
    let kind = match (i.recurring, o.is_override) {
        (false, _) => EventKind::SingleInstance,
        (true, false) => EventKind::Occurrence,
        (true, true) => EventKind::Exception,
    };
    let (organizer, organizer_address) = i
        .organizer
        .as_ref()
        .map(|p| (p.name.clone(), p.email.clone()))
        .unwrap_or_default();
    Event {
        id: format!("{}{key}:{}", super::PREFIX, o.start),
        subject: if i.summary.trim().is_empty() { tr!("(no title)").into() } else { i.summary.clone() },
        start: o.start,
        end: o.end,
        all_day: i.all_day,
        location: i.location.clone(),
        organizer,
        organizer_address,
        // no invite answers through dav (no scheduling): it is yours to edit
        is_organizer: true,
        response: Response::None,
        show_as: if i.transparent {
            ShowAs::Free
        } else if i.tentative {
            ShowAs::Tentative
        } else {
            ShowAs::Busy
        },
        is_cancelled: i.cancelled,
        is_recurring: i.recurring,
        kind,
        series_master_id: if i.recurring { format!("{}{key}:series", super::PREFIX) } else { String::new() },
        response_requested: false,
        online_meeting_url: None,
        categories: i.categories.clone(),
        calendar_id: cal_id.to_owned(),
        preview: i.description.chars().take(300).collect(),
        attendees: i
            .attendees
            .iter()
            .map(|a| Attendee {
                name: a.name.clone(),
                address: a.email.clone(),
                kind: match a.role.as_str() {
                    "OPT-PARTICIPANT" => AttendeeKind::Optional,
                    "NON-PARTICIPANT" => AttendeeKind::Resource,
                    _ => AttendeeKind::Required,
                },
                response: response_of(&a.partstat),
            })
            .collect(),
        // caldav has no "allow new time proposals"
        new_times_off: false,
    }
}

/// a colour of its own for a calendar without one, the same every time
fn hue_of(id: &str) -> f32 {
    let n = id.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    (n % 360) as f32 / 360.
}

/// "#rrggbb" -> colour
fn hex_color(s: &str) -> Option<gpui::Hsla> {
    let hex = s.strip_prefix('#')?;
    let v = u32::from_str_radix(hex.get(..6)?, 16).ok()?;
    Some(gpui::rgb(v).into())
}

impl Shell {
    /// The switched on dav calendars.
    pub(crate) fn dav_calendars(&self) -> Vec<DavCal> {
        self.settings
            .dav
            .iter()
            .flat_map(|a| {
                a.collections
                    .iter()
                    .filter(|c| c.enabled && c.is_calendar())
                    .map(|c| DavCal {
                        id: coll_id(&c.url),
                        name: super::shown_coll(a, c),
                        can_write: c.can_write,
                        account: super::shown_name(a),
                    })
            })
            .collect()
    }

    /// The colour of a dav calendar: its own from the server, else one from its id.
    pub(crate) fn dav_color(&self, id: &str) -> gpui::Hsla {
        self.dav_coll(id)
            .and_then(|(_, c)| hex_color(&c.color))
            .unwrap_or_else(|| gpui::hsla(hue_of(id), 0.55, 0.5, 1.))
    }

    /// The events of the switched on dav calendars in [start, end) into the calendar.
    pub(crate) fn dav_fill_calendar(&mut self, start: i64, end: i64) {
        self.dav_load();
        let tz = local_tz();
        let mut events = Vec::new();
        let mut index = std::mem::take(&mut self.dav.index);
        index.retain(|_, r| !self.dav_is_cal_url(&r.coll));
        'outer: for a in &self.settings.dav {
            for c in a.collections.iter().filter(|c| c.enabled && c.is_calendar()) {
                let id = coll_id(&c.url);
                if self.cal.hidden.contains(&id) {
                    continue;
                }
                let Some(st) = self.dav.colls.get(&c.url) else { continue };
                for (href, item) in &st.items {
                    let key = item_key(&c.url, href);
                    let occ = dav::ical::occurrences(&item.data, start, end, tz);
                    if !occ.is_empty() {
                        index.insert(
                            key.clone(),
                            ItemRef {
                                acct: a.id.clone(),
                                coll: c.url.clone(),
                                href: href.clone(),
                            },
                        );
                    }
                    for o in &occ {
                        events.push(event_of(o, &key, &id));
                        if events.len() >= MAX_EVENTS {
                            break 'outer;
                        }
                    }
                }
            }
        }
        events.sort_by_key(|e| e.start);
        self.dav.index = index;
        self.cal.dav = events;
        self.cal.apply_filter();
    }

    fn dav_is_cal_url(&self, url: &str) -> bool {
        self.settings
            .dav
            .iter()
            .any(|a| a.collections.iter().any(|c| c.url == url && c.is_calendar()))
    }

    /// The object behind an event id, with what we have of it.
    pub(crate) fn dav_item_of(&self, event_id: &str) -> Option<(ItemRef, dav::Item)> {
        let (key, _) = parse_event_id(event_id)?;
        let r = self.dav.index.get(key)?.clone();
        let item = self.dav.colls.get(&r.coll)?.items.get(&r.href)?.clone();
        Some((r, item))
    }

    /// "Other calendars" in the left pane of the calendar: one row per dav calendar with
    /// its colour and a box to hide it, and a button to sync now. Scrolls when long.
    pub(crate) fn dav_side(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let cals = self.dav_calendars();
        if cals.is_empty() {
            return None;
        }
        let busy = !self.dav.busy.is_empty();
        let mut rows = v_flex()
            .id("dav-cals")
            .max_h(px(LIST_MAX_H))
            .overflow_y_scroll()
            .gap_1();
        for (i, c) in cals.iter().enumerate() {
            let on = !self.cal.hidden.contains(&c.id);
            let id = c.id.clone();
            let color = self.dav_color(&c.id);
            rows = rows.child(
                h_flex()
                    .id(("dav-cal", i))
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .tooltip({
                        let t = SharedString::from(format!("{} · {}", c.account, if c.can_write { tr!("you can change it") } else { tr!("read only") }));
                        move |w, cx| gpui_kit::component::tooltip::Tooltip::new(t.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_calendar(id.clone(), cx)))
                    .child(crate::calendar::check_box(on, color))
                    .child(div().text_sm().truncate().child(c.name.clone())),
            );
        }
        let errors: Vec<String> = self.dav.errors.values().take(2).cloned().collect();
        Some(
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .px_1()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr!("Other calendars")),
                        )
                        .child(
                            Button::new("dav-refresh")
                                .icon(IconName::RefreshCw)
                                .xsmall()
                                .ghost()
                                .loading(busy)
                                .tooltip(tr!("Sync the CalDAV calendars now"))
                                .on_click(cx.listener(|this, _, _, cx| this.dav_sync_all(cx))),
                        ),
                )
                .child(rows)
                .children(errors.into_iter().map(|e| {
                    div().text_xs().text_color(p.danger).child(e.chars().take(160).collect::<String>())
                })),
        )
    }

    /// The calendar a new event is saved in, when that can be a dav one: None means the
    /// calendar of the account itself.
    pub(crate) fn dav_new_target(&self) -> Option<String> {
        let writable: Vec<DavCal> = self.dav_calendars().into_iter().filter(|c| c.can_write).collect();
        if let Some(t) = &self.dav.new_target
            && writable.iter().any(|c| &c.id == t)
        {
            return Some(t.clone());
        }
        // an imap / pop account has no calendar of its own: the first dav one
        if self.kind_of(&self.active_id).is_mail_server() {
            return writable.first().map(|c| c.id.clone());
        }
        None
    }

    /// "Save in" for a new event, when there are dav calendars to pick.
    pub(crate) fn dav_target_pick(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let f = self.cal.form.as_ref()?;
        if f.editing.is_some() {
            return None;
        }
        let writable: Vec<DavCal> = self.dav_calendars().into_iter().filter(|c| c.can_write).collect();
        if writable.is_empty() {
            return None;
        }
        let own = !self.kind_of(&self.active_id).is_mail_server();
        let target = self.dav_new_target();
        let label = target
            .as_ref()
            .and_then(|t| writable.iter().find(|c| &c.id == t))
            .map_or_else(|| self.account_name(&self.active_id), |c| c.name.clone());
        let this = cx.entity().downgrade();
        let items: Vec<(Option<String>, String)> = own
            .then(|| (None, self.account_name(&self.active_id)))
            .into_iter()
            .chain(writable.iter().map(|c| (Some(c.id.clone()), format!("{} ({})", c.name, c.account))))
            .collect();
        Some(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().text_sm().text_color(p.muted).child(tr!("Save in")))
                .child(
                    Button::new("dav-save-in")
                        .label(label)
                        .small()
                        .outline()
                        .dropdown_caret(true)
                        .dropdown_menu(move |mut menu, _, _| {
                            // a long list scrolls in the menu
                            menu = menu.scrollable(true).max_h(px(320.));
                            for (id, name) in &items {
                                let (t, id) = (this.clone(), id.clone());
                                menu = menu.item(PopupMenuItem::new(name.clone()).checked(id == target).on_click(
                                    move |_, _, cx| {
                                        let id = id.clone();
                                        let _ = t.update(cx, |s, cx| {
                                            s.dav.new_target = id;
                                            cx.notify();
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_go_both_ways() {
        assert_eq!(parse_event_id("dav:abc:1700000000"), Some(("abc", Some(1_700_000_000))));
        assert_eq!(parse_event_id("dav:abc:series"), Some(("abc", None)));
        assert_eq!(parse_event_id("AAMk-outlook-id"), None);
        assert_eq!(item_key("a", "b"), item_key("a", "b"));
        assert_ne!(item_key("a", "b"), item_key("a", "c"));
    }

    #[test]
    fn an_occurrence_becomes_an_event() {
        let o = Occurrence {
            start: 10,
            end: 20,
            info: dav::ical::EventInfo {
                summary: String::new(),
                recurring: true,
                transparent: true,
                attendees: vec![dav::ical::Person { partstat: "DECLINED".into(), ..Default::default() }],
                ..Default::default()
            },
            is_override: false,
        };
        let e = event_of(&o, "k", "dav:c");
        assert_eq!(e.id, "dav:k:10");
        assert_eq!(e.subject, "(no title)");
        assert_eq!(e.series_master_id, "dav:k:series");
        assert_eq!(e.show_as, ShowAs::Free);
        assert_eq!(e.attendees[0].response, Response::Declined);
        assert!(!e.can_answer());
        assert_eq!(hex_color("#ff0000"), Some(gpui::rgb(0xff0000).into()));
        assert_eq!(hex_color("nope"), None);
    }
}
