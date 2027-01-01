// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Insert variable": a searchable list in groups, each with what it means and what it
//! gives now. The same list pops up while typing {{ in the editor (then the editor
//! keeps the focus and the owner passes the keys on).

use lang::{tk, tr};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    px,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::catalog::{SIG_BY_NAME, find};
use super::{Ctx, Mode, expand};
use crate::theme::Palette;

/// A variable was picked (its text), or the list was closed (None).
pub struct VarPicked(pub Option<SharedString>);

const COOKIE: &str = "{{KM_Cookie}}";
/// meaning of {{KM_Cookie}} while the quote list is empty
pub(crate) const NO_QUOTES: &str =
    tk!("No quotes yet: add them in Settings > Signatures & templates, Your quotes");

/// One line of the list: a variable of the catalog, or a signature by its name.
#[derive(Clone)]
struct Item {
    group: &'static str,
    insert: SharedString,
    meaning: SharedString,
}

/// `{{KM_Signature:"name"}}` for a name, its quotes kept with a backslash.
fn sig_var(name: &str) -> String {
    format!("{{{{KM_Signature:\"{}\"}}}}", name.replace('"', "\\\""))
}

/// The hits of the catalog, with the example of a signature by name changed into one
/// line per real signature. A search on a signature name finds it too.
fn items(query: &str, ctx: &Ctx) -> Vec<Item> {
    let hits = find(query);
    let q = query.trim().to_ascii_lowercase();
    let all_sigs = hits.iter().any(|v| v.insert == SIG_BY_NAME);
    let sigs: Vec<Item> = ctx
        .signatures
        .iter()
        .filter(|(n, _)| !n.trim().is_empty())
        .filter(|(n, _)| all_sigs || (!q.is_empty() && n.to_ascii_lowercase().contains(&q)))
        .map(|(n, _)| Item {
            group: tr!("Insert"),
            insert: sig_var(n.trim()).into(),
            meaning: tr!("The signature \"{n}\"", n = n.trim()).into(),
        })
        .collect();
    let mut out = Vec::with_capacity(hits.len() + sigs.len());
    let mut placed = sigs.is_empty();
    for v in hits {
        if v.insert == SIG_BY_NAME && !placed {
            out.extend(sigs.iter().cloned());
            placed = true;
            continue;
        }
        // no quotes yet: say where they go, else it only gives an empty line
        let meaning = if v.insert == COOKIE && ctx.cookies.trim().is_empty() {
            lang::text(NO_QUOTES).into()
        } else {
            lang::text(v.meaning).into()
        };
        out.push(Item {
            group: v.group,
            insert: v.insert.into(),
            meaning,
        });
    }
    if !placed {
        out.extend(sigs);
    }
    out
}

pub struct VarPicker {
    /// None: the autocomplete, the query comes from the editor
    input: Option<Entity<InputState>>,
    query: String,
    selected: usize,
    ctx: Rc<Ctx>,
    palette: Palette,
    _sub: Option<gpui::Subscription>,
}

impl EventEmitter<VarPicked> for VarPicker {}

/// What a variable gives now, short, for the list.
fn example(insert: &str, ctx: &Ctx) -> String {
    let out = expand(insert, ctx, Mode::Plain).text;
    let one: String = out
        .replace(super::CURSOR, "")
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(40)
        .collect();
    if one.trim().is_empty() {
        "(empty here)".into()
    } else {
        one
    }
}

impl VarPicker {
    /// The list with its own search field (the button).
    pub fn new(ctx: Rc<Ctx>, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Search a variable")));
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this: &mut Self, i, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Change => {
                    this.query = i.read(cx).value().to_string();
                    this.selected = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.pick(cx),
                _ => {}
            }
        });
        Self {
            input: Some(input),
            query: String::new(),
            selected: 0,
            ctx,
            palette,
            _sub: Some(sub),
        }
    }

    /// The autocomplete: no field, `set_query` follows the typing.
    pub fn auto(ctx: Rc<Ctx>, palette: Palette) -> Self {
        Self {
            input: None,
            query: String::new(),
            selected: 0,
            ctx,
            palette,
            _sub: None,
        }
    }

    pub fn set_query(&mut self, q: &str, cx: &mut Context<Self>) {
        if self.query != q {
            self.query = q.to_owned();
            self.selected = 0;
            cx.notify();
        }
    }

    pub fn has_hits(&self) -> bool {
        !items(&self.query, &self.ctx).is_empty()
    }

    /// Up or down in the list.
    pub fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let n = items(&self.query, &self.ctx).len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + 1) % n
        } else {
            (self.selected + n - 1) % n
        };
        cx.notify();
    }

    /// Enter: the one that is marked.
    pub fn pick(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = items(&self.query, &self.ctx).get(self.selected) {
            cx.emit(VarPicked(Some(v.insert.clone())));
        }
    }
}

impl Render for VarPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let hits = items(&self.query, &self.ctx);
        let mut list = v_flex().id("var-list").max_h(px(320.)).overflow_y_scroll();
        let mut group = "";
        for (i, v) in hits.iter().enumerate() {
            if v.group != group {
                group = v.group;
                list = list.child(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_0p5()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.muted)
                        .child(lang::text(v.group)),
                );
            }
            let on = i == self.selected;
            let insert = v.insert.clone();
            let hover = p.raised;
            list = list.child(
                v_flex()
                    .id(("var", i))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.selected))
                    .hover(move |s| s.bg(hover))
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_between()
                            .child(div().text_sm().text_color(p.accent).truncate().child(v.insert.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text)
                                    .truncate()
                                    .child(SharedString::from(example(&v.insert, &self.ctx))),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).truncate().child(v.meaning.clone()))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(VarPicked(Some(insert.clone())))
                    })),
            );
        }
        if hits.is_empty() {
            list = list.child(div().p_2().text_sm().text_color(p.muted).child(tr!("No variable like that")));
        }
        v_flex()
            .id("var-picker")
            .w(crate::theme::spx(380.))
            .p_2()
            .text_color(p.text)
            .gap_1()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .occlude()
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "down" => this.step(true, cx),
                    "up" => this.step(false, cx),
                    "escape" => cx.emit(VarPicked(None)),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(if self.input.is_some() {
                                tr!("Insert variable")
                            } else {
                                tr!("Variables, Enter to insert")
                            }),
                    )
                    .child(
                        div()
                            .id("var-close")
                            .cursor_pointer()
                            .text_color(p.muted)
                            .child(gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Close).size(px(14.)))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(VarPicked(None)))),
                    ),
            )
            .children(self.input.as_ref().map(|i| Input::new(i).small()))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx {
            signatures: vec![
                ("Work".into(), "<div>W</div>".into()),
                ("Say \"hi\"".into(), "<div>H</div>".into()),
            ],
            ..Ctx::default()
        }
    }

    #[test]
    fn the_cookie_says_where_the_quotes_go_when_there_are_none() {
        let meaning = |c: &Ctx| {
            items("cookie", c)
                .iter()
                .find(|i| i.insert.as_ref() == COOKIE)
                .map(|i| i.meaning.to_string())
                .unwrap_or_default()
        };
        assert_eq!(meaning(&Ctx::default()), NO_QUOTES);
        let some = Ctx {
            cookies: "Carpe diem".into(),
            ..Ctx::default()
        };
        assert_ne!(meaning(&some), NO_QUOTES);
        assert_eq!(example(COOKIE, &some), "Carpe diem");
    }

    #[test]
    fn signature_names_in_the_list() {
        let c = ctx();
        let all = items("", &c);
        assert!(all.iter().any(|i| i.insert.as_ref() == "{{KM_Signature:\"Work\"}}"));
        assert!(!all.iter().any(|i| i.insert.as_ref() == SIG_BY_NAME));
        // the name with a quote still gives the right one back
        let hi = all
            .iter()
            .find(|i| i.meaning.contains("Say"))
            .map(|i| i.insert.to_string())
            .unwrap_or_default();
        assert_eq!(expand(&hi, &c, Mode::Plain).text, "H");
        // a search on the name finds it
        assert!(items("work", &c).iter().any(|i| i.insert.contains("Work")));
        // no signatures: the example stays
        assert!(items("", &Ctx::default()).iter().any(|i| i.insert.as_ref() == SIG_BY_NAME));
    }
}
