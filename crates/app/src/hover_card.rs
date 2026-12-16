// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The contact card on hover, like outlook: rest the mouse on the sender or a name
//! on To or Cc and after OPEN_MS the card comes. It stays while the mouse is on the
//! name or the card and goes CLOSE_MS after both are left. The pin keeps it open, X
//! closes it, a click somewhere else too. Used by the reading pane and the mail window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClipboardItem, Context, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, point, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::compose::contact_card::CardInfo;
use crate::state::Shell;
use crate::theme::Palette;
use crate::views::avatar::Pic;

pub(crate) const OPEN_MS: u64 = 600;
pub(crate) const CLOSE_MS: u64 = 300;
const CARD_W: f32 = 420.;
const AVATAR: f32 = 56.;

/// Who the card is for and where the mouse was.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub name: String,
    pub addr: String,
    /// the mail the name belongs to, the card goes when another mail opens
    pub mail: String,
    pub at: Point<Pixels>,
    /// the sender check of the mail failed
    pub unverified: bool,
}

#[derive(Default)]
struct State {
    /// a newer hover or leave wins over an older timer
    round: u64,
    shown: Option<Target>,
    over_name: bool,
    over_card: bool,
    pinned: bool,
    more: bool,
    /// the directory is asked for the shown person already
    asked: bool,
}

thread_local! {
    /// per place: "r" the reading pane, "w:<id>" a mail window
    static CARDS: RefCell<HashMap<String, State>> = RefCell::new(HashMap::new());
}

fn with<R>(place: &str, f: impl FnOnce(&mut State) -> R) -> R {
    CARDS.with(|c| f(c.borrow_mut().entry(place.to_owned()).or_default()))
}

/// What a timer does when it fires. Pure, so the rules are tested.
#[derive(Debug, PartialEq)]
enum Fire {
    Open(Target),
    Close,
    Nothing,
}

fn on_open_timer(st: &State, round: u64, t: &Target) -> Fire {
    if st.round == round && st.over_name && st.shown.as_ref() != Some(t) {
        Fire::Open(t.clone())
    } else {
        Fire::Nothing
    }
}

fn on_close_timer(st: &State, round: u64) -> Fire {
    if st.round == round && !st.over_name && !st.over_card && !st.pinned && st.shown.is_some() {
        Fire::Close
    } else {
        Fire::Nothing
    }
}

fn apply(st: &mut State, f: Fire) -> bool {
    match f {
        Fire::Open(t) => {
            // a pinned card stays for its person
            if st.pinned {
                return false;
            }
            st.shown = Some(t);
            st.more = false;
            st.asked = false;
            true
        }
        Fire::Close => {
            st.shown = None;
            st.more = false;
            true
        }
        Fire::Nothing => false,
    }
}

fn later<V: 'static>(place: String, ms: u64, cx: &mut Context<V>, f: impl FnOnce(&State) -> Fire + 'static) {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(Duration::from_millis(ms)).await;
        let _ = this.update(cx, |_, cx| {
            let changed = with(&place, |st| {
                let fire = f(st);
                apply(st, fire)
            });
            if changed {
                cx.notify();
            }
        });
    })
    .detach();
}

/// The mouse is on a name now.
pub(crate) fn name_enter<V: 'static>(place: &str, t: Target, cx: &mut Context<V>) {
    let round = with(place, |st| {
        st.over_name = true;
        st.round += 1;
        st.round
    });
    later(place.to_owned(), OPEN_MS, cx, move |st| on_open_timer(st, round, &t));
}

/// The mouse left a name or the card.
fn left<V: 'static>(place: &str, card: bool, cx: &mut Context<V>) {
    let round = with(place, |st| {
        if card {
            st.over_card = false;
        } else {
            st.over_name = false;
        }
        st.round += 1;
        st.round
    });
    later(place.to_owned(), CLOSE_MS, cx, move |st| on_close_timer(st, round));
}

pub(crate) fn name_leave<V: 'static>(place: &str, cx: &mut Context<V>) {
    left(place, false, cx);
}

/// A click on a name: the card at once.
pub(crate) fn open_now(place: &str, t: Target) {
    with(place, |st| {
        st.round += 1;
        st.shown = Some(t);
        st.more = false;
        st.asked = false;
    });
}

/// Keep the card open until X or a click somewhere else.
pub(crate) fn pin(place: &str) {
    with(place, |st| st.pinned = true);
}

/// Also from outside: the big card of compose opens, the small one goes.
pub(crate) fn close(place: &str) {
    with(place, |st| {
        st.round += 1;
        (st.shown, st.pinned, st.over_card, st.more) = (None, false, false, false);
    });
}

/// a name that opens the card on hover and at once on a click
pub(crate) fn hover_name<V: 'static>(
    el: gpui::Stateful<gpui::Div>,
    place: SharedString,
    name: String,
    addr: String,
    mail: String,
    unverified: bool,
    cx: &mut Context<V>,
) -> gpui::Stateful<gpui::Div> {
    let t = move |window: &Window| Target {
        name: name.clone(),
        addr: addr.clone(),
        mail: mail.clone(),
        at: window.mouse_position(),
        unverified,
    };
    let (t2, place2) = (t.clone(), place.clone());
    el.on_hover(cx.listener(move |_, over: &bool, window, cx| {
        if *over {
            name_enter(&place, t(window), cx);
        } else {
            name_leave(&place, cx);
        }
    }))
    .on_click(cx.listener(move |_, _, window, cx| {
        open_now(&place2, t2(window));
        cx.notify();
    }))
}

/// What the host knows of a person: the photo, the fields of the contact and of the
/// directory, the out of office.
#[derive(Default)]
pub(crate) struct Known {
    pub photo: Option<Arc<Pic>>,
    pub info: CardInfo,
    pub away: Option<crate::hover_dir::Away>,
    /// photo and job title of the manager, when they are known allready
    pub manager_photo: Option<Arc<Pic>>,
    pub manager_title: String,
    /// the teams presence, work accounts only
    pub presence: Option<mail::presence::Presence>,
    /// the colour of the dot: the status, or out of office when the auto reply is on
    pub dot: Option<u32>,
    /// the directory is still being asked
    pub looking: bool,
}

/// What the contacts, the directory (work accounts) and the demo know of an address.
pub(crate) fn known_of(s: &Shell, addr: &str) -> Known {
    let key = addr.to_ascii_lowercase();
    let contact = s
        .people
        .list
        .iter()
        .find(|c| c.emails.iter().any(|e| e.to_ascii_lowercase() == key));
    let base = match contact {
        Some(c) => crate::compose::contact_card::info_from_contact(c),
        None if s.demo => crate::compose::contact_card::demo_info(),
        None => CardInfo::default(),
    };
    let dir = if s.demo { None } else { s.dir_card(addr) };
    let info = match dir {
        Some(d) => crate::hover_dir::fill_empty(base, &d.info),
        None => base,
    };
    let (manager_photo, manager_title) = match &info.manager {
        Some((_, a)) => (
            s.photos.get(a),
            s.dir_card(a).map(|d| d.info.title.clone()).unwrap_or_default(),
        ),
        None => (None, String::new()),
    };
    Known {
        photo: s.photos.get(addr),
        away: dir.and_then(|d| d.away.clone()),
        info,
        manager_photo,
        manager_title,
        presence: s.presence_of(addr).cloned(),
        dot: s.dot_rgb(addr),
        looking: !s.demo && s.dir_cards.is_asking(addr),
    }
}

/// Ask the directory once per shown person, after this render (never in it).
fn ask_directory<V: 'static>(addr: &str, shell: &WeakEntity<Shell>, cx: &mut Context<V>) {
    let (s, a) = (shell.clone(), addr.to_owned());
    cx.defer(move |cx| {
        let _ = s.update(cx, |s, cx| s.want_dir_card(&a, cx));
    });
}

/// The card of `place` when it is open for `mail`, None else.
pub(crate) fn layer<V: 'static>(
    place: &str,
    mail: &str,
    know: impl FnOnce(&str, &App) -> Known,
    shell: WeakEntity<Shell>,
    scale: f32,
    p: &Palette,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let (t, pinned, more, ask) = with(place, |st| {
        // another mail is open: the card of the old one goes
        if st.shown.as_ref().is_some_and(|t| t.mail != mail) {
            (st.shown, st.pinned) = (None, false);
        }
        let ask = !st.asked;
        st.asked = true;
        st.shown.clone().map(|t| (t, st.pinned, st.more, ask))
    })?;
    if ask {
        ask_directory(&t.addr, &shell, cx);
    }
    let k = know(&t.addr, cx);
    let card = card(SharedString::from(place.to_owned()), &t, k, pinned, more, shell, scale, p, cx);
    Some(
        gpui::deferred(
            gpui::anchored()
                .position(t.at + point(px(-24.), px(18.)))
                .snap_to_window_with_margin(px(8.))
                .child(card),
        )
        .into_any_element(),
    )
}

#[allow(clippy::too_many_arguments)]
fn card<V: 'static>(
    place: SharedString,
    t: &Target,
    k: Known,
    pinned: bool,
    more: bool,
    shell: WeakEntity<Shell>,
    scale: f32,
    p: &Palette,
    cx: &mut Context<V>,
) -> AnyElement {
    let shown_name = if t.name.trim().is_empty() { t.addr.clone() } else { t.name.trim().to_owned() };
    let mut bg = p.surface;
    bg.a = 1.;
    let sub = crate::hover_parts::subtitle(&k.info);
    let head = h_flex()
        .items_start()
        .gap_3()
        .p_4()
        .child(
            // relative: the presence dot sits in the corner, like teams
            div()
                .relative()
                .flex_none()
                .size(px(AVATAR))
                .child(crate::views::avatar::avatar(&shown_name, k.photo.clone(), AVATAR, scale))
                .children(k.dot.map(|rgb| crate::hover_parts::presence_dot(rgb, p))),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .pt_1()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .truncate()
                        .child(SharedString::from(shown_name.clone())),
                )
                .when(!sub.is_empty(), |d| {
                    d.child(div().text_sm().text_color(p.muted).truncate().child(SharedString::from(sub)))
                }),
        )
        .child(
            h_flex()
                .flex_none()
                .child(
                    Button::new("hc-pin")
                        .icon(if pinned { IconName::PinOff } else { IconName::Pin })
                        .xsmall()
                        .ghost()
                        .when(pinned, |b| b.outline())
                        .tooltip(if pinned { "Unpin" } else { "Pin, keep the card open" })
                        .on_click(cx.listener({
                            let place = place.clone();
                            move |_, _, _, cx| {
                            with(&place, |st| st.pinned = !st.pinned);
                            cx.notify();
                        }})),
                )
                .child(
                    Button::new("hc-close")
                        .icon(IconName::X)
                        .xsmall()
                        .ghost()
                        .tooltip("Close")
                        .on_click(cx.listener({
                            let place = place.clone();
                            move |_, _, _, cx| {
                                close(&place);
                                cx.notify();
                            }
                        })),
                ),
        );
    let status = crate::hover_parts::status_box(&k, p);
    let actions = actions(&t.name, &t.addr, shell.clone(), p);
    let cells = crate::hover_parts::detail_cells(&t.addr, &k.info);
    let contact =
        crate::hover_parts::details(crate::hover_parts::shown_cells(&cells, more), &shell, p);
    let org = if more {
        crate::hover_parts::organisation(place.clone(), t, &k, scale, p, cx)
    } else {
        None
    };
    // after "Show more" with only the address known
    let nothing = more && cells.len() <= 2 && org.is_none();
    let toggle = div()
        .id("hc-more")
        .px_4()
        .py_2()
        .border_t_1()
        .border_color(p.border)
        .text_sm()
        .text_color(p.accent)
        .cursor_pointer()
        .hover(|s| s.underline())
        .child(if more { "Show less" } else { "Show more" })
        .on_click(cx.listener({
            let place = place.clone();
            move |_, _, _, cx| {
                with(&place, |st| st.more = !st.more);
                cx.notify();
            }
        }));
    v_flex()
        .id("hover-card")
        .relative()
        .occlude()
        .w(crate::theme::spx(CARD_W))
        .bg(bg)
        .text_color(p.text)
        .border_1()
        .border_color(p.border)
        .rounded(px(6.))
        .shadow_lg()
        .child(watch_mouse(place.clone(), cx))
        // a click outside closes it, a pinned one stays
        .on_mouse_down_out(cx.listener(move |_, _, _, cx| {
            let pinned = with(&place, |st| st.pinned);
            if !pinned {
                close(&place);
                cx.notify();
            }
        }))
        .child(head)
        .when(t.unverified, |d| {
            let domain = crate::views::sender::split_addr(&t.addr).1.trim_start_matches('@').to_owned();
            d.child(div().px_4().pb_2().text_xs().text_color(p.danger).child(SharedString::from(
                format!("The sender check failed. The mail says it is from {domain}."),
            )))
        })
        .children(status)
        .child(actions)
        .child(contact)
        .children(org)
        .when(nothing, |d| {
            d.child(
                div()
                    .px_4()
                    .pb_3()
                    .text_xs()
                    .text_color(p.muted)
                    .child(if k.looking {
                        "Looking this person up..."
                    } else {
                        "Nothing more is known about this person."
                    }),
            )
        })
        .child(toggle)
        .into_any_element()
}

/// a few pixels round the card still count as on it, a shaky hand on the edge
const CARD_SLACK: f32 = 6.;

/// Is the mouse on the card: by its bounds on every move, not by the hover of gpui.
/// That one said "left" now and then while the mouse was still on the card, and then
/// the card went away under the mouse.
fn watch_mouse<V: 'static>(place: SharedString, cx: &mut Context<V>) -> AnyElement {
    let view = cx.entity().downgrade();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let area = bounds.dilate(px(CARD_SLACK));
            window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Bubble {
                    return;
                }
                let inside = area.contains(&e.position);
                if inside == with(&place, |st| st.over_card) {
                    return;
                }
                let _ = view.update(cx, |_, cx| {
                    if inside {
                        with(&place, |st| {
                            st.over_card = true;
                            st.round += 1;
                        });
                    } else {
                        left(&place, true, cx);
                    }
                });
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// Send mail, Meeting, Copy address, Add to contacts: an icon over a short label
fn actions(name: &str, addr: &str, shell: WeakEntity<Shell>, p: &Palette) -> AnyElement {
    type Act = Box<dyn Fn(&mut Window, &mut App)>;
    let (a1, a2, a3, a4) = (addr.to_owned(), addr.to_owned(), addr.to_owned(), addr.to_owned());
    let n = name.to_owned();
    let (s1, s2, s4) = (shell.clone(), shell.clone(), shell);
    let list: Vec<(&'static str, IconName, &'static str, Act)> = vec![
        ("hc-mail", IconName::Mail, "Send mail", Box::new(move |_, cx| {
            let a = a1.clone();
            let _ = s1.update(cx, |s, cx| s.compose_to(a, cx));
        })),
        ("hc-meet", IconName::CalendarPlus, "Meeting", Box::new(move |w, cx| {
            let a = a2.clone();
            let _ = s2.update(cx, |s, cx| s.new_meeting_with(a, w, cx));
        })),
        ("hc-copy", IconName::Copy, "Copy address", Box::new(move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(a3.clone()));
        })),
        ("hc-add", IconName::UserPlus, "Add to contacts", Box::new(move |w, cx| {
            let (n, a) = (n.clone(), a4.clone());
            let _ = s4.update(cx, |s, cx| s.add_to_contacts(n, a, w, cx));
        })),
    ];
    let mut row = h_flex().px_2().pb_3().gap_1();
    for (id, icon, label, f) in list {
        row = row.child(
            v_flex()
                .id(id)
                .flex_1()
                .items_center()
                .gap_1()
                .py_2()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(p.raised))
                .child(div().text_color(p.accent).child(icon))
                .child(div().text_xs().child(label))
                .on_click(move |_, w, cx| f(w, cx)),
        );
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(addr: &str) -> Target {
        Target {
            name: "Ann".into(),
            addr: addr.into(),
            mail: "m1".into(),
            at: Point::default(),
            unverified: false,
        }
    }

    #[test]
    fn opens_only_when_still_on_the_name() {
        let mut st = State { round: 3, over_name: true, ..State::default() };
        assert_eq!(on_open_timer(&st, 3, &t("a@example.com")), Fire::Open(t("a@example.com")));
        // a newer move came
        assert_eq!(on_open_timer(&st, 2, &t("a@example.com")), Fire::Nothing);
        st.over_name = false;
        assert_eq!(on_open_timer(&st, 3, &t("a@example.com")), Fire::Nothing);
        // already shown for this one
        st.over_name = true;
        st.shown = Some(t("a@example.com"));
        assert_eq!(on_open_timer(&st, 3, &t("a@example.com")), Fire::Nothing);
    }

    #[test]
    fn closes_only_when_off_both_and_not_pinned() {
        let mut st = State { round: 5, shown: Some(t("a@example.com")), ..State::default() };
        assert_eq!(on_close_timer(&st, 5), Fire::Close);
        assert_eq!(on_close_timer(&st, 4), Fire::Nothing);
        st.over_card = true;
        assert_eq!(on_close_timer(&st, 5), Fire::Nothing);
        st.over_card = false;
        st.pinned = true;
        assert_eq!(on_close_timer(&st, 5), Fire::Nothing);
        st.pinned = false;
        st.shown = None;
        assert_eq!(on_close_timer(&st, 5), Fire::Nothing);
    }

    #[test]
    fn a_pinned_card_is_not_replaced() {
        let mut st = State { pinned: true, shown: Some(t("a@example.com")), ..State::default() };
        assert!(!apply(&mut st, Fire::Open(t("b@example.com"))));
        assert_eq!(st.shown, Some(t("a@example.com")));
        st.pinned = false;
        assert!(apply(&mut st, Fire::Open(t("b@example.com"))));
        assert_eq!(st.shown, Some(t("b@example.com")));
        assert!(apply(&mut st, Fire::Close));
        assert_eq!(st.shown, None);
    }

    #[test]
    fn open_now_and_close() {
        open_now("test-place", t("c@example.com"));
        assert!(with("test-place", |st| st.shown.is_some()));
        with("test-place", |st| st.pinned = true);
        close("test-place");
        assert!(with("test-place", |st| st.shown.is_none() && !st.pinned));
    }
}
