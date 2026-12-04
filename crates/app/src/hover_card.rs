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

use crate::compose::contact_card::{CardInfo, field};
use crate::state::Shell;
use crate::theme::Palette;
use crate::views::avatar::Pic;

pub(crate) const OPEN_MS: u64 = 600;
pub(crate) const CLOSE_MS: u64 = 300;
const CARD_W: f32 = 384.;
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
    });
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

/// What the host knows of a person: the photo and the fields of the contact.
#[derive(Default)]
pub(crate) struct Known {
    pub photo: Option<Arc<Pic>>,
    pub info: CardInfo,
}

/// What the contacts and the demo know of an address.
pub(crate) fn known_of(s: &Shell, addr: &str) -> Known {
    let key = addr.to_ascii_lowercase();
    let contact = s
        .people
        .list
        .iter()
        .find(|c| c.emails.iter().any(|e| e.to_ascii_lowercase() == key));
    let info = match contact {
        Some(c) => crate::compose::contact_card::info_from_contact(c),
        None if s.demo => crate::compose::contact_card::demo_info(),
        None => CardInfo::default(),
    };
    Known { photo: s.photos.get(addr), info }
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
    let (t, pinned, more) = with(place, |st| {
        // another mail is open: the card of the old one goes
        if st.shown.as_ref().is_some_and(|t| t.mail != mail) {
            (st.shown, st.pinned) = (None, false);
        }
        st.shown.clone().map(|t| (t, st.pinned, st.more))
    })?;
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
    let head = h_flex()
        .items_start()
        .gap_3()
        .p_4()
        .child(
            div()
                .flex_none()
                .size(px(AVATAR))
                .child(crate::views::avatar::avatar(&shown_name, k.photo, AVATAR, scale)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .pt_1()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(SharedString::from(shown_name.clone())),
                )
                .when(!k.info.title.is_empty(), |d| {
                    d.child(div().text_sm().truncate().child(SharedString::from(k.info.title.clone())))
                })
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .truncate()
                        .child(SharedString::from(t.addr.clone())),
                ),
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
    let actions = actions(&t.name, &t.addr, shell, p);
    let mut contact = v_flex()
        .px_4()
        .py_3()
        .gap_2()
        .border_t_1()
        .border_color(p.border)
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Contact"))
        .child(field(IconName::Mail, "Email", &t.addr, true, p));
    let i = &k.info;
    let extra = !i.phones.is_empty()
        || !i.department.is_empty()
        || !i.company.is_empty()
        || !i.office.is_empty()
        || !i.location.is_empty();
    if more {
        for ph in &i.phones {
            contact = contact.child(field(IconName::Phone, "Phone", ph, true, p));
        }
        for (icon, label, v) in [
            (IconName::Building2, "Department", &i.department),
            (IconName::Building2, "Company", &i.company),
            (IconName::Building2, "Office", &i.office),
            (IconName::MapPin, "Location", &i.location),
        ] {
            if !v.is_empty() {
                contact = contact.child(field(icon, label, v, false, p));
            }
        }
        if !extra {
            contact = contact.child(
                div().text_xs().text_color(p.muted).child("Nothing more is known about this person."),
            );
        }
    }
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
        .occlude()
        .w(px(CARD_W))
        .bg(bg)
        .text_color(p.text)
        .border_1()
        .border_color(p.border)
        .rounded(px(6.))
        .shadow_lg()
        .on_hover(cx.listener({
            let place = place.clone();
            move |_, over: &bool, _, cx| {
                if *over {
                    with(&place, |st| {
                        st.over_card = true;
                        st.round += 1;
                    });
                } else {
                    left(&place, true, cx);
                }
            }
        }))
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
        .child(actions)
        .child(contact)
        .child(toggle)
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
