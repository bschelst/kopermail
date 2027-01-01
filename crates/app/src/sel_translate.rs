// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Translate a selection: right click on selected text of a mail, "Translate
//! selection", and the translation shows in a small card at the mouse. Only the
//! selected text goes out, and only after that click. The reading pane and the mail
//! window both use it.

use lang::tr;
use gpui::{AnyElement, Context, ParentElement, Pixels, Point, SharedString, Styled, div, prelude::*, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::theme::Palette;
use crate::translate_api::{self, Service};
use crate::translate_view::Mt;

/// every new card has a own round, a answer for a closed or older card is dropped
static ROUND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The card of one translated selection.
pub(crate) struct SelMt {
    at: Point<Pixels>,
    state: Mt,
    round: u64,
    error: Option<String>,
}

/// Where the card goes in the view that has it.
pub(crate) type Slot<V> = fn(&mut V) -> &mut Option<SelMt>;

/// Translate `text` and show it in the card of `slot` at `at`. The service and language
/// come from the caller: the shell has them, a mail window asks the shell.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run<V: 'static>(
    view: &mut V,
    slot: Slot<V>,
    at: Point<Pixels>,
    text: &str,
    service: Result<Service, String>,
    into: String,
    demo: bool,
    rt: &tokio::runtime::Runtime,
    cx: &mut Context<V>,
) {
    let round = ROUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let fail = |e: String| SelMt { at, state: Mt::Idle, round, error: Some(e) };
    let (part, cut) = translate_api::cap_text(text);
    let service = match service {
        _ if demo => Err(tr!("Demo mode: nothing is sent to a translation service").to_owned()),
        _ if part.trim().is_empty() => Err(tr!("Select some text first").to_owned()),
        s => s,
    };
    let service = match service {
        Ok(s) => s,
        Err(e) => {
            *slot(view) = Some(fail(e));
            return cx.notify();
        }
    };
    let by = service.name();
    *slot(view) = Some(SelMt { at, state: Mt::Busy { by }, round, error: None });
    cx.notify();
    let job = rt.spawn(translate_api::translate(service, part.to_owned(), into.clone()));
    cx.spawn(async move |this, cx| {
        let out = job
            .await
            .map_err(|_| tr!("the translation stopped").to_owned())
            .and_then(|r| r);
        let _ = this.update(cx, |v, cx| {
            let Some(card) = slot(v).as_mut().filter(|c| c.round == round) else {
                return;
            };
            match out {
                Ok(t) => {
                    card.state = Mt::Done { text: t.text.into(), cut, from: t.from, into, by };
                }
                Err(e) => {
                    tracing::info!("translate selection: {e}");
                    card.state = Mt::Idle;
                    card.error = Some(tr!("Not translated: {e}", e = e));
                }
            }
            cx.notify();
        });
    })
    .detach();
}

/// The card, when `slot` has one: at the mouse, closed with x or a click next to it.
pub(crate) fn card<V: 'static>(view: &V, slot: fn(&V) -> &Option<SelMt>, close: Slot<V>, p: &Palette, cx: &mut Context<V>) -> Option<AnyElement> {
    let c = slot(view).as_ref()?;
    let (title, body, copy): (String, AnyElement, Option<SharedString>) = match (&c.state, &c.error) {
        (_, Some(e)) => (tr!("Translate selection").into(), div().text_color(p.muted).child(SharedString::from(e.clone())).into_any_element(), None),
        (Mt::Busy { by }, _) => (tr!("Translating with {by}...", by = by), div().into_any_element(), None),
        (Mt::Done { text, cut, from, into, by }, _) => (
            crate::views::translated::mt_title(from.as_deref(), into, by),
            v_flex()
                .gap_1()
                .child(crate::views::plain_select::plain_view("sel-mt-text", text))
                .when(*cut, |d| d.child(div().text_xs().text_color(p.muted).child(tr!("Only the first part of the selection is translated."))))
                .into_any_element(),
            Some(text.clone()),
        ),
        (Mt::Idle, None) => return None,
    };
    let shut = move |v: &mut V, cx: &mut Context<V>| {
        *close(v) = None;
        cx.notify();
    };
    let head = h_flex()
        .gap_2()
        .items_center()
        .child(div().text_color(p.muted).child(IconName::Languages))
        .child(div().flex_1().text_sm().text_color(p.muted).child(title))
        .when_some(copy, |d, text| {
            d.child(
                Button::new("sel-mt-copy")
                    .icon(IconName::Copy)
                    .xsmall()
                    .ghost()
                    .tooltip(tr!("Copy the translation"))
                    .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()))),
            )
        })
        .child(
            Button::new("sel-mt-close")
                .icon(IconName::Close)
                .xsmall()
                .ghost()
                .tooltip(tr!("Close"))
                .on_click(cx.listener(move |v, _, _, cx| shut(v, cx))),
        );
    let panel = v_flex()
        .id("sel-mt-card")
        .occlude()
        .w(px(420.))
        .max_h(px(360.))
        .overflow_y_scroll()
        .gap_2()
        .p_3()
        .bg(p.surface)
        .text_color(p.text)
        .border_1()
        .border_color(p.border)
        .rounded_md()
        .shadow_md()
        .child(head)
        .child(div().line_height(gpui::relative(1.5)).child(body))
        .on_mouse_down_out(cx.listener(move |v, _, _, cx| shut(v, cx)));
    Some(
        gpui::deferred(
            gpui::anchored()
                .position(c.at + gpui::point(px(4.), px(8.)))
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(2)
        .into_any_element(),
    )
}
