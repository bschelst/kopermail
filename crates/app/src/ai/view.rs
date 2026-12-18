// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The AI panel at the right of the open mail.

use gpui::{
    ClipboardItem, Context, InteractiveElement as _, IntoElement as _, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};

use super::AiTask;
use crate::state::Shell;
use crate::theme::Palette;

/// the floating AI panel: a card at the bottom right, over the page
const FLOAT_W: f32 = 380.;
const FLOAT_MAX_H: f32 = 520.;
/// distance of the floating card to the edges of the page
const FLOAT_MARGIN: f32 = 16.;
/// the card is never made smaller than this, also on a small page
const FLOAT_MIN_W: f32 = 240.;
const FLOAT_MIN_H: f32 = 120.;
/// the card starts above the status bar, it lies over the whole window now
const FLOAT_START_UP: f32 = 28.;
/// the low row at the bottom of the page with the floating panel made small (a pill)
const PILL_ROW_H: f32 = 44.;
/// the page next to the AI panel at the side keeps this much, the panel gives way first
const PAGE_MIN_W: f32 = 420.;
const SIDE_MIN_W: f32 = 260.;
/// the event form (360) and a bit of the week next to it, plus the side panel
const CAL_FORM_ROOM: f32 = 360. + 160. + SIDE_MIN_W;


/// how long the Copy button of the answer says "Copied"
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1500);

/// What the small dot next to "AI" says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AiDot {
    Busy,
    Answer,
    Error,
}

/// busy wins, then an error, then an answer. Idle with nothing: no dot.
/// what the dot means, for the tooltip next to it
pub(crate) fn dot_words(d: AiDot) -> &'static str {
    match d {
        AiDot::Busy => "Working on an answer",
        AiDot::Answer => "An answer is ready",
        AiDot::Error => "The last question failed",
    }
}

pub(crate) fn ai_dot(busy: bool, answer: bool, error: bool) -> Option<AiDot> {
    if busy {
        Some(AiDot::Busy)
    } else if error {
        Some(AiDot::Error)
    } else if answer {
        Some(AiDot::Answer)
    } else {
        None
    }
}

fn dot_color(d: AiDot, p: &Palette) -> gpui::Hsla {
    match d {
        AiDot::Busy => p.warning,
        AiDot::Answer => p.success,
        AiDot::Error => p.danger,
    }
}

impl Shell {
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
    fn float_clamped(&self, (right, bottom): (f32, f32)) -> (f32, f32) {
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
    fn float_card_size(&self, bottom: f32) -> (f32, f32) {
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
        let at = self.ai.float_at.unwrap_or((FLOAT_MARGIN, FLOAT_MARGIN + FLOAT_START_UP));
        let (right, bottom) = self.float_clamped(at);
        let owner = cx.entity().downgrade();
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                // the window size, the card stays in it
                .child(crate::ui::size_probe(self.ai.float_page.clone(), owner.clone()))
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

    /// the state dot of the AI, the same on the strip and in the status bar
    fn ai_state_dot(&self, p: &Palette) -> Option<gpui::Div> {
        let d = ai_dot(self.ai.busy, self.ai.answer.is_some(), self.ai.error.is_some())?;
        Some(div().flex_none().size(px(6.)).rounded_full().bg(dot_color(d, p)))
    }

    /// The big panel is on the screen (not closed, not made small).
    fn ai_panel_big(&self) -> bool {
        let always = matches!(self.settings.agents.panel.as_str(), "right" | "bottom" | "floating");
        !self.ai.dismissed && (self.ai.open || always) && !self.ai_small() && !self.ai_squeezed()
    }

    /// "AI" in the status bar, on every page with AI on and an assistant picked. A mail
    /// being written: its own panel open or closed. A mail or the calendar: the panel
    /// open, or small when it is open. Elsewhere grey, there is nothing to ask about
    pub(crate) fn ai_status_button(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Button> {
        if !self.ai_ready() {
            return None;
        }
        // the tabs of mails being written are on the mail page only
        let writing = self
            .compose_active
            .filter(|_| self.view == crate::state::View::Mail)
            .and_then(|i| self.compose_tabs.get(i))
            .cloned();
        if let Some(c) = writing {
            let open = c.read(cx).ai_panel_open();
            return Some(
                Button::new("status-ai")
                    .icon(IconName::Sparkles)
                    .label("AI")
                    .xsmall()
                    .ghost()
                    .selected(open)
                    .tooltip(if open { "Close the AI panel of this mail" } else { "Open the AI panel of this mail" })
                    .on_click(move |_, _, cx| c.update(cx, |v, cx| v.toggle_ai_panel(cx))),
            );
        }
        let has_subject = match self.view {
            crate::state::View::Mail => self.selected().is_some(),
            crate::state::View::Calendar => true,
            _ => false,
        };
        if !has_subject {
            return Some(
                Button::new("status-ai")
                    .icon(IconName::Sparkles)
                    .label("AI")
                    .xsmall()
                    .ghost()
                    .disabled(true)
                    .tooltip("Open a mail or the calendar to use AI"),
            );
        }
        let big = self.ai_panel_big();
        // the dot alone says nothing, the tip says it in words
        let what = if big { "Make the AI panel small" } else { "Open the AI panel" };
        let tip = match ai_dot(self.ai.busy, self.ai.answer.is_some(), self.ai.error.is_some()) {
            Some(d) => format!("{what}\n{}", dot_words(d)),
            None => what.to_owned(),
        };
        Some(
            Button::new("status-ai")
                .icon(IconName::Sparkles)
                .label("AI")
                .xsmall()
                .ghost()
                .tooltip(tip)
                .children(self.ai_state_dot(p))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if big {
                        this.set_ai_small(true, cx);
                    } else {
                        this.ai.dismissed = false;
                        this.ai.open = true;
                        this.set_ai_small(false, cx);
                        this.ensure_ai_input(window, cx);
                    }
                    cx.notify();
                })),
        )
    }

    /// the panel made small, a setting so it stays so after a restart
    pub(crate) fn ai_small(&self) -> bool {
        self.settings.agents.panel_small
    }

    pub(crate) fn set_ai_small(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.ai_small() != on {
            self.update_settings(|s| s.agents.panel_small = on, cx);
        }
    }

    pub(crate) fn ai_floating(&self) -> bool {
        // a floating card lay over the event form (its Save button too)
        self.settings.agents.panel == "floating" && !self.cal_form_open()
    }

    /// The new or changed event form is open in the calendar: the AI goes at the
    /// side then, not over it or under it
    fn cal_form_open(&self) -> bool {
        self.view == crate::state::View::Calendar && self.cal.form.is_some()
    }

    /// No room for the event form and the side panel both: the panel is a strip
    /// then, the form keeps its width. The setting itself stays as it was
    fn ai_squeezed(&self) -> bool {
        let (w, _) = self.ai.area.get();
        self.cal_form_open() && w > 0. && w < CAL_FORM_ROOM
    }

    /// A page with the AI panel where the setting wants it: at the right, under it, or
    /// floating over it at the bottom right. Mail and calendar both use this.
    pub(crate) fn with_ai(
        &self,
        body: impl gpui::IntoElement,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let Some(panel) = self.ai_panel(p, cx) else {
            return div().size_full().child(body);
        };
        let page = match self.ai_place() {
            // made small: a pill in a low row of its own at the bottom right, so it
            // never lies over the last row of a list or a mail
            "floating" if self.ai_small() => v_flex()
                .size_full()
                .child(div().flex_1().min_h_0().w_full().child(body))
                .child(
                    h_flex()
                        .flex_none()
                        .h(px(PILL_ROW_H))
                        .w_full()
                        .px(px(FLOAT_MARGIN))
                        .justify_end()
                        .items_center()
                        .child(div().occlude().child(panel)),
                ),
            // the card itself is drawn by ai_float_layer, over the whole window: in the
            // page it could not leave the reading pane
            "floating" => {
                self.ai.float_here.set(true);
                div().size_full().child(body)
            }
            "bottom" => {
                // made small: only the low bar. Nothing asked yet: just the buttons and
                // the question field, it grows when it works or has an answer
                let has_content =
                    self.ai.busy || self.ai.answer.is_some() || self.ai.error.is_some();
                let height = if self.ai_small() {
                    32.
                } else if has_content {
                    260.
                } else {
                    // room for the buttons on two lines and the question field
                    168.
                };
                v_flex()
                    .size_full()
                    .child(div().flex_1().min_h_0().w_full().child(body))
                    .child(
                        div()
                            .h(px(height))
                            .flex_none()
                            .w_full()
                            .border_t_1()
                            .border_color(p.border)
                            .child(panel),
                    )
            }
            // the page keeps a useful width, the panel gives way first (down to its
            // own smallest width); with less room than that it goes under the page,
            // see ai_place
            _ => h_flex()
                .size_full()
                .child(
                    div()
                        .flex_1()
                        .min_w(crate::theme::spx(PAGE_MIN_W))
                        .h_full()
                        .child(body),
                )
                .child(panel),
        };
        // the width of the whole area, for ai_place the next frame
        page.relative().child(crate::ui::size_probe(
            self.ai.area.clone(),
            cx.entity().downgrade(),
        ))
    }

    /// Where the panel goes: the setting, but with the button a panel at the side on
    /// an area too narrow for the page and the panel next to each other goes under the
    /// page. "Always right" stays right, the user asked that one on purpose.
    fn ai_place(&self) -> &str {
        if self.cal_form_open() {
            return "right";
        }
        let set = self.settings.agents.panel.as_str();
        let side = !matches!(set, "bottom" | "floating" | "right");
        let (w, _) = self.ai.area.get();
        if side && w > 0. && w < (PAGE_MIN_W + SIDE_MIN_W) * crate::theme::text_scale() {
            "bottom"
        } else {
            set
        }
    }

    /// The AI panel made small: a narrow strip (a low bar at the bottom), a click
    /// makes it big again. A spinner dot shows it is still busy.
    fn ai_strip(&self, bottom: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        // the hover colour of lists is see-through, over the surface it is solid: the
        // pill must stay opaque, also with the mouse on it
        let hover = p.surface.blend(p.raised);
        let base = if bottom { h_flex() } else { v_flex() };
        base.id("ai-strip")
            .flex_none()
            .when(bottom && !self.ai_floating(), |d| d.w_full().h(px(32.)).px_3().border_t_1())
            .when(self.ai_floating(), |d| {
                d.h(px(32.)).px_3().border_1().rounded_full().shadow_lg()
            })
            .when(!bottom, |d| d.h_full().w(px(32.)).py_3().border_l_1())
            .items_center()
            .gap_2()
            .bg(p.surface)
            .border_color(p.border)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.set_ai_small(false, cx);
                cx.notify();
            }))
            .child(div().text_color(p.accent).child(IconName::Sparkles))
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("AI"),
            )
            // orange busy, green an answer, red an error, nothing when idle
            .children(self.ai_state_dot(p))
            // the arrow where the minimize button of the big panel is: right (at the
            // bottom), on top of the strip at the side
            .when(bottom, |d| d.child(div().flex_1()))
            .child(div().text_color(p.muted).child(if bottom {
                IconName::ChevronUp
            } else {
                IconName::ChevronLeft
            }))
            .into_any_element()
    }

    /// Translate, with a menu of the languages of the user (with flags), like the
    /// translate of outlook, and "Other language..." for the rest.
    fn translate_button(&self, busy: bool, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use gpui_kit::component::menu::DropdownMenu as _;
        let this = cx.entity().downgrade();
        let setting = self.settings.agents.translate_into.clone();
        Button::new("ai-translate")
            .icon(IconName::Languages)
            .label("Translate")
            .small()
            .outline()
            .disabled(busy)
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let pick = std::rc::Rc::new(move |idx: Option<u8>, window: &mut gpui::Window, cx: &mut gpui::App| {
                    let _ = t.update(cx, |s, cx| match idx {
                        Some(i) => s.ai_run(AiTask::Translate(i), cx),
                        None => s.open_lang_pick(window, cx),
                    });
                });
                crate::langs::picker::translate_menu(menu, &setting, pick)
            })
    }

    /// "Other language...": the search popup in the panel.
    pub(crate) fn open_lang_pick(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let p = crate::theme::palette(cx);
        let picker = gpui::AppContext::new(cx, |cx| crate::langs::picker::LangPicker::new(p, window, cx));
        let sub = cx.subscribe(&picker, |s, _, ev: &crate::langs::picker::LangPicked, cx| {
            s.ai.lang_pick = None;
            if let Some(i) = ev.0 {
                s.ai_run(AiTask::Translate(i), cx);
            }
            cx.notify();
        });
        self.ai.lang_pick = Some((picker, sub));
        cx.notify();
    }

    pub fn ai_panel(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.ai_on() {
            return None;
        }
        // always shown when the setting says so, else only after the AI button
        let always = matches!(
            self.settings.agents.panel.as_str(),
            "right" | "bottom" | "floating"
        );
        if self.ai.dismissed || (!self.ai.open && !always) {
            return None;
        }
        // mail without a mail open: nothing to ask about, the panel only took room.
        // Busy or with an answer it stays.
        let idle = !self.ai.busy && self.ai.answer.is_none() && self.ai.error.is_none();
        // the same rule for mail and calendar: hidden when there is nothing to ask about.
        // The calendar can answer questions about the whole week, but only after the AI
        // button asked for it
        let nothing_to_ask = match self.view {
            crate::state::View::Mail => self.selected().is_none() && self.ai.results.is_none(),
            crate::state::View::Calendar => self.cal.open_event().is_none() && !self.ai.open,
            _ => false,
        };
        if nothing_to_ask && idle {
            return None;
        }
        // the calendar: the open event in stead of a mail
        let on_calendar = self.view == crate::state::View::Calendar;
        let floating = self.ai_floating();
        // a floating panel made small is a low pill, like the bottom bar
        let bottom = self.ai_place() == "bottom" || floating;
        if self.ai_small() || self.ai_squeezed() {
            return Some(self.ai_strip(bottom, p, cx));
        }
        let (_, float_bottom) =
            self.float_clamped(self.ai.float_at.unwrap_or((FLOAT_MARGIN, FLOAT_MARGIN)));
        let (float_w, float_max_h) = self.float_card_size(float_bottom);
        let who = self
            .chosen_ai()
            .map(|a| a.name)
            .unwrap_or_else(|| "no assistant chosen".into());
        let busy = self.ai.busy;
        let task_button = |id: &'static str, t: AiTask, icon: IconName, cx: &mut Context<Self>| {
            Button::new(id)
                .icon(icon)
                .label(if on_calendar {
                    t.event_label()
                } else {
                    t.label()
                })
                .small()
                .outline()
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.ai_run(t, cx)))
        };
        let answer = self.ai.answer.clone();
        let copy = answer.clone().unwrap_or_default();
        let can_reply =
            !on_calendar && answer.is_some() && self.ai.task == Some(AiTask::DraftReply);
        Some(
            v_flex()
                .id("ai-panel")
                .when(floating, |d| {
                    d.w(px(float_w))
                        .max_h(px(float_max_h))
                        .flex_none()
                        .border_1()
                        .rounded_lg()
                        .shadow_xl()
                })
                .when(!bottom, |d| {
                    d.w(self.pane_size(settings::Pane::AiSide))
                        .min_w(crate::theme::spx(SIDE_MIN_W))
                        .flex_shrink(1.)
                        .border_l_1()
                        .h_full()
                        .relative()
                        // a band on the left edge drags it wider
                        .child(self.pane_grip(settings::Pane::AiSide, true, p, cx))
                })
                .when(bottom && !floating, |d| d.w_full().h_full().flex_none())
                .overflow_hidden()
                .p_4()
                .gap_3()
                .bg(p.surface)
                .border_color(p.border)
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        // floating: the header is the handle to move the card
                        .when(floating, |d| {
                            d.cursor(gpui::CursorStyle::OpenHand)
                            .on_mouse_up(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                                    if this.ai.float_drag.take().is_some() {
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                    // double click: back to its place at the bottom right
                                    if ev.click_count >= 2 {
                                        this.ai.float_at = None;
                                        this.ai.float_drag = None;
                                        cx.notify();
                                        cx.stop_propagation();
                                        return;
                                    }
                                    let at = this.float_clamped(
                                        this.ai.float_at.unwrap_or((FLOAT_MARGIN, FLOAT_MARGIN)),
                                    );
                                    this.ai.float_drag = Some((ev.position, at));
                                    // draws again, with the listeners of the drag
                                    cx.notify();
                                    // not a text selection in the mail under it
                                    cx.stop_propagation();
                                }),
                            )
                        })
                        .child(div().text_color(p.accent).child(IconName::Sparkles))
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("AI"))
                        .child(div().flex_1())
                        // the assistant on the same line, right, saves a line
                        .child(div().text_xs().text_color(p.muted).child(who))
                        .child(
                            Button::new("ai-min")
                                .icon(if bottom {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .xsmall()
                                .ghost()
                                .tooltip("Make the AI panel small (the answer stays)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_ai_small(true, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("ai-close")
                                .icon(IconName::Close)
                                .xsmall()
                                .ghost()
                                .tooltip("Close the AI panel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ai.open = false;
                                    this.ai.dismissed = true;
                                    cx.notify();
                                })),
                        ),
                )
                // only this part scrolls: the header (title, close, the handle to move a
                // floating card) stays in view with a long answer
                .child(
                    // the bar shows there is more under the edge. The floating card has no
                    // fixed height (size_full gave a body of 0 px), as flex column the body
                    // brings his own height and shrinks when the card hits its max
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .child(
                    v_flex()
                        .id("ai-body")
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.ai.scroll)
                        .gap_3()
                .child(if on_calendar {
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(task_button(
                            "ai-sum",
                            AiTask::Summarize,
                            IconName::FileText,
                            cx,
                        ))
                        .child(task_button(
                            "ai-agenda",
                            AiTask::Agenda,
                            IconName::SquareCheck,
                            cx,
                        ))
                        .child(task_button(
                            "ai-draft",
                            AiTask::DraftReply,
                            IconName::Reply,
                            cx,
                        ))
                        .child(task_button(
                            "ai-free",
                            AiTask::FreeSlot,
                            IconName::CalendarPlus,
                            cx,
                        ))
                } else {
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(task_button(
                            "ai-sum",
                            AiTask::Summarize,
                            IconName::FileText,
                            cx,
                        ))
                        .child(task_button(
                            "ai-draft",
                            AiTask::DraftReply,
                            IconName::Reply,
                            cx,
                        ))
                        .child(task_button(
                            "ai-todo",
                            AiTask::Actions,
                            IconName::SquareCheck,
                            cx,
                        ))
                        .child(self.translate_button(busy, cx))
                })
                .children(self.ai.lang_pick.as_ref().map(|(e, _)| e.clone()))
                // the found mails of a search, the question goes about them
                .children(self.ai.results.as_ref().filter(|_| !on_calendar).map(|r| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(p.border)
                        .bg(p.selected)
                        .child(div().text_color(p.accent).child(IconName::Search))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .child(format!("Questions go about the {} found mails", r.count)),
                        )
                        .child(
                            Button::new("ai-results-x")
                                .icon(IconName::Close)
                                .xsmall()
                                .ghost()
                                .tooltip("Ask about the open mail again")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ai.results = None;
                                    cx.notify();
                                })),
                        )
                }))
                .children(self.ai.question.as_ref().map(|q| {
                    h_flex()
                        .gap_2()

                        .child(div().flex_1().child(Input::new(q).small()))
                        .child(
                            Button::new("ai-ask")
                                .icon(IconName::Send)
                                .small()
                                .primary()
                                .disabled(busy)
                                .tooltip(if on_calendar {
                                    "Ask the question about this event"
                                } else if self.ai.results.is_some() {
                                    "Ask the question about the found mails"
                                } else {
                                    "Ask the question about this mail"
                                })
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.ai_run(AiTask::Ask, cx)),
                                ),
                        )
                }))
                .when(busy, |d| {
                    d.child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(crate::ai::thinking(self.ai.started, p))
                            .child(
                                crate::ai::stop_button("ai-stop")
                                    .on_click(cx.listener(|this, _, _, cx| this.ai_stop(cx))),
                            ),
                    )
                })
                .children(self.ai.error.clone().map(|e| {
                    div()
                        .text_sm()
                        .text_color(p.danger)
                        .child(SharedString::from(e))
                }))
                .children(answer.map(|a| {
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .p_3()
                                .text_sm()
                                .bg(p.bg)
                                .border_1()
                                .border_color(p.border)
                                .child(super::answer_view("ai-answer", &a)),
                        )
                        // one line under the answer: the reminder left, the actions right
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1p5()
                                        .items_center()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .child(
                                            gpui_kit::component::Icon::new(IconName::Info)
                                                .size(px(12.)),
                                        )
                                        .child(div().truncate().child("AI can be wrong, check it")),
                                )
                                .child({
                                    // a short "Copied" with a check, else the click felt dead
                                    let copied = self
                                        .ai
                                        .copied_at
                                        .is_some_and(|t| t.elapsed() < COPIED_FOR);
                                    Button::new("ai-copy")
                                        .icon(if copied { IconName::Check } else { IconName::Copy })
                                        .label(if copied { "Copied" } else { "Copy" })
                                        .small()
                                        .outline()
                                        .tooltip("Copy the answer")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy.clone(),
                                            ));
                                            this.ai.copied_at = Some(std::time::Instant::now());
                                            cx.notify();
                                            // draw again when the time is up, back to "Copy"
                                            cx.spawn_in(window, async move |this, cx| {
                                                cx.background_executor().timer(COPIED_FOR).await;
                                                let _ = this.update(cx, |_, cx| cx.notify());
                                            })
                                            .detach();
                                        }))
                                })
                                .when(can_reply, |d| {
                                    d.child(
                                        Button::new("ai-use-reply")
                                            .icon(IconName::Reply)
                                            .label("Use as reply")
                                            .small()
                                            .primary()
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.ai_reply(cx)),
                                            ),
                                    )
                                }),
                        )
                }))
                )
                .vertical_scrollbar(&self.ai.scroll),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod dot_tests {
    use super::*;

    #[test]
    fn the_dot_shows_the_state() {
        assert_eq!(ai_dot(false, false, false), None);
        assert_eq!(ai_dot(true, true, true), Some(AiDot::Busy));
        assert_eq!(ai_dot(false, true, false), Some(AiDot::Answer));
        assert_eq!(ai_dot(false, true, true), Some(AiDot::Error));
        assert_eq!(ai_dot(false, false, true), Some(AiDot::Error));
    }
}
