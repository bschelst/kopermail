// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the preview draws: the dark backdrop, the bar with the tools, the pages (or
//! the text) in a column that scrolls.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::{Content, DocViewer, PdfView, pages};
use crate::theme::Palette;

/// fixed width fonts for the text preview, the first one installed is used
const MONO_FONTS: [&str; 10] = [
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Liberation Mono",
    "Ubuntu Mono",
    "Cascadia Mono",
    "Consolas",
    "SF Mono",
    "Menlo",
    "Courier New",
    "Courier",
];

/// The fixed width font out of the installed ones; "monospace" when none of the list
/// is there (fontconfig may still know it).
pub(crate) fn mono_font(installed: &[String]) -> &'static str {
    MONO_FONTS
        .iter()
        .find(|f| installed.iter().any(|i| i.eq_ignore_ascii_case(f)))
        .copied()
        .unwrap_or("monospace")
}

/// the dark edge around the panel and the height of its bar (as the picture viewer)
const PAD: f32 = 28.;
const BAR_H: f32 = 48.;
/// one arrow key scrolls this far
const KEY_STEP: f32 = 60.;

impl DocViewer {
    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let page = self.view.get().1 * 0.9;
        match k.key.as_str() {
            "escape" => self.close(window, cx),
            "+" | "=" | "kp_add" => self.zoom_in(cx),
            "-" | "kp_subtract" => self.zoom_out(cx),
            "0" => self.fit(cx),
            "down" => self.scroll_by(KEY_STEP, cx),
            "up" => self.scroll_by(-KEY_STEP, cx),
            "pagedown" | "space" => self.scroll_by(page, cx),
            "pageup" => self.scroll_by(-page, cx),
            "home" => self.scroll_by(f32::MIN / 2., cx),
            "end" => self.scroll_by(f32::MAX / 2., cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn scroll_by(&mut self, dy: f32, cx: &mut Context<Self>) {
        let mut o = self.scroll.offset();
        let max = f32::from(self.scroll.max_offset().y);
        o.y = px((f32::from(o.y) - dy).clamp(-max, 0.));
        self.scroll.set_offset(o);
        cx.notify();
    }

    fn tool(
        &self,
        id: &'static str,
        icon: IconName,
        tip: &'static str,
        cx: &mut Context<Self>,
        f: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Button {
        Button::new(id)
            .icon(icon)
            .small()
            .ghost()
            .tooltip(tip)
            .on_click(cx.listener(move |v, _, window, cx| f(v, window, cx)))
    }

    fn sub_line(&self) -> String {
        match &self.content {
            Content::Pdf(p) => {
                let n = p.sizes.len();
                let at = pages::current(&self.page_heights(), self.scrolled(), self.view.get().1) + 1;
                let more = if p.total > n { tr!(" (the first {n} of {total} shown)", n = n, total = p.total) } else { String::new() };
                tr!("Page {at} of {n}{more}", at = at, n = n, more = more)
            }
            Content::Text(t) if t.cut => tr!("Text, only the start is shown").into(),
            Content::Text(_) => tr!("Text").into(),
            Content::Loading => tr!("Loading...").into(),
            Content::Failed(_) => String::new(),
        }
    }

    fn bar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let pdf = matches!(self.content, Content::Pdf(_));
        let sep = || div().w(px(1.)).h(px(20.)).mx_1().bg(p.border);
        h_flex()
            .flex_none()
            .h(px(BAR_H))
            .px_3()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(self.name.clone())))
                    .child(div().text_xs().text_color(p.muted).truncate().child(SharedString::from(self.sub_line()))),
            )
            .when(pdf, |b| {
                b.child(self.tool("dv-out", IconName::ZoomOut, tr!("Zoom out (-)"), cx, |v, _, cx| v.zoom_out(cx)))
                    .child(
                        div()
                            .w(px(52.))
                            .text_sm()
                            .text_center()
                            .child(SharedString::from(format!("{:.0}%", self.zoom_now() * 100.))),
                    )
                    .child(self.tool("dv-in", IconName::ZoomIn, tr!("Zoom in (+)"), cx, |v, _, cx| v.zoom_in(cx)))
                    .child(
                        Button::new("dv-fit")
                            .label(tr!("Fit width"))
                            .small()
                            .when(self.zoom.is_none(), |b| b.outline())
                            .when(self.zoom.is_some(), |b| b.ghost())
                            .tooltip(tr!("Fit the width of the window (0)"))
                            .on_click(cx.listener(|v, _, _, cx| v.fit(cx))),
                    )
                    .child(sep())
            })
            .child(
                Button::new("dv-open")
                    .icon(IconName::ExternalLink)
                    .label(tr!("Open with program"))
                    .small()
                    .ghost()
                    .on_click(cx.listener(|v, _, _, cx| v.open_with_program(cx))),
            )
            .child(
                Button::new("dv-save")
                    .icon(IconName::Download)
                    .label(tr!("Save as..."))
                    .small()
                    .ghost()
                    .on_click(cx.listener(|v, _, _, cx| v.save_as(cx))),
            )
            .child(sep())
            .child(self.tool("dv-close", IconName::X, tr!("Close (Esc)"), cx, |v, w, cx| v.close(w, cx)))
    }

    fn message(&self, text: String, p: &Palette, cx: &mut Context<Self>, failed: bool) -> AnyElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(div().text_color(if failed { p.danger } else { p.muted }).child(SharedString::from(text)))
            .when(failed, |d| {
                d.child(
                    Button::new("dv-open-big")
                        .icon(IconName::ExternalLink)
                        .label(tr!("Open with program"))
                        .outline()
                        .on_click(cx.listener(|v, _, _, cx| v.open_with_program(cx))),
                )
            })
            .into_any_element()
    }

    fn page_column(&self, pdf: &PdfView, p: &Palette) -> AnyElement {
        let z = self.zoom_now();
        let mut col = v_flex().items_center().gap(px(pages::GAP)).py(px(pages::GAP)).min_w_full();
        for (i, (w, h)) in pdf.sizes.iter().enumerate() {
            let (w, h) = (w * z, h * z);
            let page = div().flex_none().w(px(w)).h(px(h)).bg(gpui::white()).border_1().border_color(p.border);
            let page = match pdf.tex.get(&i) {
                Some((_, t)) => page.child(gpui::img(t.clone()).size_full().object_fit(ObjectFit::Fill)),
                None if pdf.bad_pages.contains(&i) => page
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(gpui::black())
                    .text_sm()
                    .child(tr!("This page can't be shown")),
                None => page,
            };
            col = col.child(page);
        }
        col.into_any_element()
    }

    fn stage(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        match &self.content {
            Content::Loading => self.message(tr!("Loading...").into(), p, cx, false),
            Content::Failed(e) => self.message(e.clone(), p, cx, true),
            Content::Text(t) => div()
                .id("dv-text")
                .size_full()
                .overflow_scroll()
                .track_scroll(&self.scroll)
                .p_4()
                .bg(p.bg)
                .child(
                    div()
                        .font_family(mono_font(crate::emoji_look::font_names(cx)))
                        .text_sm()
                        .text_color(p.text)
                        .whitespace_nowrap()
                        .child(SharedString::from(t.text.clone())),
                )
                .into_any_element(),
            Content::Pdf(pdf) => {
                let stopped = pdf.stopped.clone();
                div()
                    .relative()
                    .size_full()
                    .child(
                        div()
                            .id("dv-pages")
                            .size_full()
                            .overflow_scroll()
                            .track_scroll(&self.scroll)
                            .bg(p.bg)
                            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()))
                            .child(self.page_column(pdf, p)),
                    )
                    .when_some(stopped, |d, s| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(12.))
                                .left(px(12.))
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(p.surface)
                                .border_1()
                                .border_color(p.border)
                                .text_sm()
                                .text_color(p.danger)
                                .child(SharedString::from(tr!("{error}, the rest of the pages is left out", error = s))),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}

impl Render for DocViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.give_back(window);
        self.scale_factor = window.scale_factor().clamp(1., 3.);
        let size = window.viewport_size();
        // the page area follows from the window size, like the picture viewer
        let w = f32::from(size.width) - 2. * (PAD + 1.);
        let h = f32::from(size.height) - 2. * (PAD + 1.) - BAR_H;
        self.view.set((w.max(1.), h.max(1.)));
        self.draw_more(cx);
        let p = crate::theme::palette(cx);
        let panel = v_flex()
            .id("dv-panel")
            .size_full()
            .bg(p.surface)
            .text_color(p.text)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(self.bar(&p, cx))
            .child(div().flex_1().min_h_0().overflow_hidden().child(self.stage(&p, cx)));
        div()
            .id("dv-layer")
            .key_context("DocViewer")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, ev, window, cx| v.on_key(ev, window, cx)))
            .on_any_mouse_down(cx.listener(|v, _, window, cx| window.focus(&v.focus, cx)))
            .absolute()
            .inset_0()
            // the top bar stays free like for the settings: it is the title bar too, the
            // card cut the app name in half and the window buttons did not work
            .top(crate::theme::spx(crate::views::shell::TOP_BAR_H))
            .p(px(PAD))
            .bg(gpui::hsla(0., 0., 0., 0.6))
            .occlude()
            .on_click(cx.listener(|v, _, window, cx| v.close(window, cx)))
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_width_font_is_picked() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(mono_font(&names(&["Arial", "consolas"])), "Consolas");
        assert_eq!(
            mono_font(&names(&["Noto Sans Mono", "DejaVu Sans Mono"])),
            "DejaVu Sans Mono"
        );
        assert_eq!(mono_font(&names(&["Arial"])), "monospace");
    }
}
