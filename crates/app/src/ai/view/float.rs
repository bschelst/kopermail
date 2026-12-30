// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The floating AI card: its size, the place on the page and dragging it around.

use std::cell::Cell;
use std::rc::Rc;

use super::*;

/// the floating AI panel: a card at the bottom right, over the page
const FLOAT_W: f32 = 380.;
const FLOAT_MAX_H: f32 = 520.;
/// the card is never made smaller than this, also on a small page
const FLOAT_MIN_W: f32 = 240.;
const FLOAT_MIN_H: f32 = 120.;
/// the card starts above the status bar, it lies over the whole window now
const FLOAT_START_UP: f32 = 28.;
/// so much higher when a event is open: Edit and Delete are at the bottom right there
const FLOAT_OVER_BUTTONS: f32 = 44.;

/// The place where the card starts, from the right and the bottom.
fn start_place(over_buttons: bool, text_scale: f32) -> (f32, f32) {
    // the buttons grow with the text size, so the room for them also
    let more = if over_buttons { FLOAT_OVER_BUTTONS * text_scale } else { 0. };
    (FLOAT_MARGIN, FLOAT_MARGIN + FLOAT_START_UP + more)
}

/// The start kept inside a small page. Not with the height of the card: in a low window that
/// pushed it over the buttons again, now the card gets lower (see float_card_size).
fn start_in((right, bottom): (f32, f32), (page_w, page_h): (f32, f32)) -> (f32, f32) {
    if page_w <= 0. || page_h <= 0. {
        return (right, bottom);
    }
    let fits = |at: f32, page: f32, card: f32| at.min((page - card).max(0.));
    (fits(right, page_w, FLOAT_MIN_W), fits(bottom, page_h, FLOAT_MIN_H + FLOAT_MARGIN))
}

/// How much of a view, that ends at `view_bottom`, lies under the card.
fn covered(view_bottom: f32, page_end: f32, card_bottom: f32, card_h: f32) -> f32 {
    if page_end <= 0. {
        return 0.;
    }
    (view_bottom - (page_end - card_bottom - card_h)).max(0.)
}

/// so high the card is with its buttons and the question field, and nothing in it yet
const FLOAT_IDLE_H: f32 = 180.;
/// less than this and a answer can not be read
const FLOAT_ANSWER_H: f32 = 320.;

/// The part of the reading pane the card may not lie over at its start.
#[derive(Default)]
pub struct FloatFree {
    /// the conversation under the mail: its size, and was it drawn this frame
    thread: crate::ui::SizeCell,
    thread_here: Cell<bool>,
    /// the mail above it, only so that a other height draws the page again
    mail: crate::ui::SizeCell,
    /// where the page ends in the window. Not its height: a window that is not maximized has
    /// a shadow around the page
    page_end: Rc<Cell<f32>>,
}

impl FloatFree {
    pub(crate) fn new_frame(&self) {
        self.thread_here.set(false);
    }

    pub(crate) fn thread_probe(&self, owner: gpui::WeakEntity<Shell>) -> gpui::Canvas<()> {
        self.thread_here.set(true);
        crate::ui::size_probe(self.thread.clone(), owner)
    }

    pub(crate) fn mail_probe(&self, owner: gpui::WeakEntity<Shell>) -> gpui::Canvas<()> {
        crate::ui::size_probe(self.mail.clone(), owner)
    }

    /// Over the whole page, a other end draws it again.
    fn page_probe(&self, owner: gpui::WeakEntity<Shell>) -> gpui::Canvas<()> {
        let end = self.page_end.clone();
        gpui::canvas(
            move |bounds, _, cx| {
                let now = f32::from(bounds.bottom());
                if (end.replace(now) - now).abs() > 0.5 {
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn thread_h(&self) -> f32 {
        if self.thread_here.get() { self.thread.get().1 } else { 0. }
    }
}

/// How far from the bottom of the page the card starts: above the conversation, that begins at
/// `mail_end`, so also above a bar under it (the tabs of open mails). Not when `need` does
/// not fit in the mail above it, that starts at `mail_top`, then it stays at `bottom`.
fn above_thread(
    bottom: f32,
    thread_h: f32,
    (mail_top, mail_end): (f32, f32),
    page_end: f32,
    need: f32,
) -> f32 {
    if thread_h <= 0. || page_end <= 0. || mail_end - mail_top - FLOAT_MARGIN < need {
        return bottom;
    }
    bottom.max(page_end - mail_end + FLOAT_MARGIN)
}

impl Shell {
    /// The height the card needs for what is in it now.
    fn float_need(&self) -> f32 {
        let idle = self.ai.answer.is_none() && self.ai.results.is_none() && !self.ai.busy;
        (if idle { FLOAT_IDLE_H } else { FLOAT_ANSWER_H }) * crate::theme::text_scale()
    }

    /// The height of the card when it lies at its start, over the end of the text. None when
    /// it is not there, or the user dragged it away.
    fn float_over_text(&self) -> Option<f32> {
        let there = self.ai_floating() && self.ai_shown() && !self.ai_small() && self.ai.float_at.is_none();
        there.then(|| self.ai.float_card.get().1)
    }

    /// Room to put under a scrolling text, so its last lines can go above the card.
    pub(crate) fn float_room(&self, view_bottom: f32) -> f32 {
        let Some(card_h) = self.float_over_text() else {
            return 0.;
        };
        covered(view_bottom, self.ai.float_free.page_end.get(), self.float_place().1, card_h)
    }

    /// The same for the text of a open event, there the card starts above the buttons.
    pub(crate) fn float_event_room(&self, buttons: bool) -> f32 {
        let under = if buttons { 0. } else { FLOAT_OVER_BUTTONS * crate::theme::text_scale() };
        self.float_over_text().map_or(0., |h| h + under)
    }

    /// Where the card is: where the user dragged it to, else its start. One place for it,
    /// the drag began 28 px lower than the card was drawn before.
    pub(super) fn float_place(&self) -> (f32, f32) {
        let event = self.view == crate::state::View::Calendar && self.cal.open_event().is_some();
        match self.ai.float_at {
            Some(at) => self.float_clamped(at),
            None => {
                let (right, bottom) = start_place(event, crate::theme::text_scale());
                // the conversation can not scroll above the card like the mail
                let mail = self.find.scroll.bounds();
                let mail = (f32::from(mail.top()), f32::from(mail.bottom()));
                let free = &self.ai.float_free;
                let end = free.page_end.get();
                let bottom = above_thread(bottom, free.thread_h(), mail, end, self.float_need());
                start_in((right, bottom), self.ai.float_page.get())
            }
        }
    }

    /// The floating card follows the mouse while its header is held. It stays inside the
    /// page: before it could be dragged over the ribbon.
    fn ai_float_move(&mut self, ev: &gpui::MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((start, (right0, bottom0))) = self.ai.float_drag else {
            return;
        };
        // button not held anymore: a quick click let the mouse up slip by before the
        // drag layer was there, and the card kept following the mouse after it
        if ev.pressed_button != Some(gpui::MouseButton::Left) {
            self.ai.float_drag = None;
            cx.notify();
            return;
        }
        let at = ev.position;
        // to the right means less room at the right, so the deltas are turned around
        let want = (
            right0 - f32::from(at.x - start.x),
            bottom0 - f32::from(at.y - start.y),
        );
        self.ai.float_at = Some(self.float_clamped(want));
        cx.notify();
    }

    /// A place of the card (distance to the right and bottom edge) kept inside the page.
    pub(super) fn float_clamped(&self, (right, bottom): (f32, f32)) -> (f32, f32) {
        let (page_w, page_h) = self.ai.float_page.get();
        if page_w <= 0. || page_h <= 0. {
            // not measured yet, the first frame
            return (right.max(0.), bottom.max(0.));
        }
        let (card_w, card_h) = self.ai.float_card.get();
        let max_right = (page_w - card_w.max(FLOAT_MIN_W)).max(0.);
        // a margin at the top too: the card height is capped at the room above it, without
        // the margin that cap and this clamp shrunk the card a bit every frame
        let max_bottom = (page_h - card_h.max(FLOAT_MIN_H) - FLOAT_MARGIN).max(0.);
        (right.clamp(0., max_right), bottom.clamp(0., max_bottom))
    }

    /// Width and highest height of the floating card at its place: never wider than the
    /// page, never higher than the room above its bottom edge (it grows upwards).
    pub(super) fn float_card_size(&self, bottom: f32) -> (f32, f32) {
        let (page_w, page_h) = self.ai.float_page.get();
        if page_w <= 0. || page_h <= 0. {
            return (FLOAT_W, FLOAT_MAX_H);
        }
        let w = FLOAT_W.min(page_w - 2. * FLOAT_MARGIN).max(FLOAT_MIN_W);
        let h = FLOAT_MAX_H
            .min(page_h - bottom - FLOAT_MARGIN)
            .max(FLOAT_MIN_H);
        (w, h)
    }

    /// The floating AI card, over the whole window so it can go everywhere (ribbon and
    /// folder list too). Only when the open page has the AI with it, see with_ai.
    pub(crate) fn ai_float_layer(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.ai.float_here.get() {
            return None;
        }
        let panel = self.ai_panel(p, cx)?;
        let (right, bottom) = self.float_place();
        let owner = cx.entity().downgrade();
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                // the window size, the card stays in it
                .child(crate::ui::size_probe(self.ai.float_page.clone(), owner.clone()))
                .child(self.ai.float_free.page_probe(owner.clone()))
                .child(self.float_drag_layer(cx))
                .child(
                    div()
                        .absolute()
                        .bottom(px(bottom))
                        .right(px(right))
                        // the card lies over the mail: without this a click in it also
                        // reached the mail text under it, and that took the keyboard,
                        // so the question field could not be typed in
                        .occlude()
                        .child(panel)
                        .child(crate::ui::size_probe(self.ai.float_card.clone(), owner)),
                )
                .into_any_element(),
        )
    }

    /// While the card is dragged: the moves and the release over the whole window, so
    /// the card keeps following when the mouse is (for a moment) outside the page.
    fn float_drag_layer(&self, cx: &mut Context<Self>) -> gpui::Canvas<()> {
        let this = cx.entity().downgrade();
        let dragging = self.ai.float_drag.is_some();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if !dragging {
                    return;
                }
                let t = this.clone();
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let _ = t.update(cx, |s, cx| s.ai_float_move(ev, cx));
                    }
                });
                window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.button == gpui::MouseButton::Left
                    {
                        let _ = this.update(cx, |s, cx| {
                            s.ai.float_drag = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_starts_above_the_buttons_of_an_open_event() {
        let (right, low) = start_place(false, 1.);
        let (same, high) = start_place(true, 1.);
        assert_eq!(right, same);
        assert_eq!(high - low, FLOAT_OVER_BUTTONS);
        // bigger text, bigger buttons
        assert!(start_place(true, 1.5).1 > high);
        assert_eq!(start_place(false, 1.5).1, low);
    }

    #[test]
    fn the_text_gets_room_for_what_the_card_covers() {
        // page 900 high, the card from 656 to 856
        assert_eq!(covered(868., 900., 44., 200.), 212.);
        assert_eq!(covered(600., 900., 44., 200.), 0., "the view ends above the card");
        assert_eq!(covered(868., 0., 44., 200.), 0., "not measured yet");
    }

    #[test]
    fn the_card_goes_above_the_conversation_only_with_room_for_it() {
        // page 818 high: the mail till 700, a conversation of 90, the status bar of 28
        assert_eq!(above_thread(44., 90., (200., 700.), 818., 320.), 134.);
        assert_eq!(above_thread(44., 90., (200., 460.), 578., 320.), 44.);
        assert_eq!(above_thread(44., 90., (200., 460.), 578., 180.), 134.);
        assert_eq!(above_thread(44., 0., (0., 0.), 818., 180.), 44., "no conversation");
        assert_eq!(above_thread(44., 90., (200., 700.), 0., 320.), 44., "not measured yet");
        // a shadow of 20 around the page moves both, the card stays on the same place
        assert_eq!(above_thread(44., 90., (220., 720.), 838., 320.), 134.);
        // with a bar of 45 for the open mails between the conversation and the status bar
        assert_eq!(above_thread(44., 90., (200., 700.), 863., 320.), 179.);
    }

    #[test]
    fn a_conversation_that_is_not_drawn_takes_no_room() {
        let f = FloatFree::default();
        f.thread.set((500., 90.));
        assert_eq!(f.thread_h(), 0.);
        f.thread_here.set(true);
        assert_eq!(f.thread_h(), 90.);
        f.new_frame();
        assert_eq!(f.thread_h(), 0.);
    }

    #[test]
    fn a_low_window_makes_the_card_lower_and_keeps_the_buttons_free() {
        let at = start_place(true, 1.);
        // a high answer of 520 does not fit above the buttons here
        assert_eq!(start_in(at, (1000., 500.)), at);
        assert_eq!(start_in(at, (0., 0.)), at, "not measured yet");
        // really no room: inside the window goes first
        let (right, bottom) = start_in(at, (200., 150.));
        assert!(right == 0. && bottom < at.1);
    }
}
