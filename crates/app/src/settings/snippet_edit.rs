// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Signatures and templates made and changed in Settings, with the same rich editor
//! as the mail window (bold, lists, links, pictures...).

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement, Styled, Window, div, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use settings::{Signature, Template, TemplateKind};

use crate::editor::RichEditor;
use crate::state::Shell;
use crate::theme::Palette;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SnippetKind {
    Signature,
    Template,
}

pub struct SnippetEdit {
    pub kind: SnippetKind,
    /// the name it had, None for a new one
    pub original: Option<String>,
    pub name: Entity<InputState>,
    pub subject: Entity<InputState>,
    pub editor: Entity<RichEditor>,
    pub error: Option<String>,
    /// the accounts it is for, empty: all
    pub accounts: Vec<String>,
    /// a template: for new mail, replies or forwards
    pub tkind: TemplateKind,
    /// a template: the signature that comes with it, None: the one of the account
    pub tsig: Option<String>,
    /// a template: "start every new reply with it", the default of its kind
    pub tdefault: bool,
    /// that box when the editor opened
    pub tdefault_was: bool,
    /// the user clicked the box, then a new kind does not change it anymore
    pub tdefault_touched: bool,
    /// the AI help of the editor
    pub(crate) ai: super::snippet_ai::SnippetAi,
    /// redraws the formatting bar while typing (bold on or off...)
    _watch: gpui::Subscription,
    /// Enter, Tab and the arrows of the editor while the autocomplete is open
    _keys: gpui::Subscription,
    /// "Insert variable" and the {{ autocomplete (templates)
    pub(crate) vars: crate::tvars::ui::VarUi,
    /// the big preview popup of a template, None when closed
    pub(crate) big: Option<super::template_preview::BigPreview>,
    /// a signature imported from outlook: its text, kept as it is while its drawn
    /// picture is in the editor
    pub(crate) exact: Option<String>,
}

impl Shell {
    pub fn edit_snippet(
        &mut self,
        kind: SnippetKind,
        original: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = &self.settings.mail;
        let (tkind, tsig) = match (kind, &original) {
            (SnippetKind::Template, Some(n)) => m
                .templates
                .iter()
                .find(|t| &t.name == n)
                .map(|t| (t.kind, t.signature.clone()))
                .unwrap_or_default(),
            _ => (TemplateKind::New, None),
        };
        let (name, subject, body, accounts) = match (kind, &original) {
            (SnippetKind::Signature, Some(n)) => m
                .signatures
                .iter()
                .find(|s| &s.name == n)
                .map(|s| {
                    (
                        s.name.clone(),
                        String::new(),
                        s.text.clone(),
                        s.accounts.clone(),
                    )
                })
                .unwrap_or_default(),
            (SnippetKind::Template, Some(n)) => m
                .templates
                .iter()
                .find(|t| &t.name == n)
                .map(|t| {
                    (
                        t.name.clone(),
                        t.subject.clone(),
                        t.body.clone(),
                        t.accounts.clone(),
                    )
                })
                .unwrap_or_default(),
            _ => Default::default(),
        };
        // an existing one: is it a default now. A new one: on when its kind has none yet
        let tdefault = match &original {
            Some(n) => m.template_is_default(n, tkind),
            None => !m.kind_has_default(tkind),
        };
        let existing = original.is_some();
        let name_in = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Name"))
                .default_value(name)
        });
        let subject_in = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Subject (optional)"))
                .default_value(subject)
        });
        let doc = crate::compose::snippet_doc(&body);
        // its data: pictures (a logo, an icon) are shown, before they were grey boxes
        // and went lost at the save
        let pics = crate::compose::sig_exact::editable_pics(&body);
        let editor = cx.new(|cx| {
            let mut e = RichEditor::new(cx);
            e.paste_pictures = true;
            e.set_doc(doc, cx);
            for f in &pics {
                if let (Some(cid), Some(p)) = (f.inline_id.as_deref(), crate::compose::picture_of(f)) {
                    e.add_picture(cid, p);
                }
            }
            // variables as tokens, a template is where they live
            e.set_show_vars(kind == SnippetKind::Template, cx);
            e
        });
        let exact = (kind == SnippetKind::Signature && settings::is_exact_signature(&body))
            .then_some(body);
        if let Some(t) = &exact {
            show_exact(&editor, t, cx);
        }
        name_in.update(cx, |s, cx| s.focus(window, cx));
        let keys = cx.subscribe(&editor, |s, _, ev: &crate::editor::PopupKey, cx| {
            crate::tvars::ui::auto_key(s, ev.0, cx);
        });
        let watch = cx.observe(&editor, |s, _, cx| {
            s.snippet_typed(cx);
            cx.notify();
        });
        self.snippet_edit = Some(SnippetEdit {
            _watch: watch,
            kind,
            original,
            name: name_in,
            subject: subject_in,
            editor,
            error: None,
            accounts,
            tkind,
            tsig,
            tdefault: kind == SnippetKind::Template && tdefault,
            tdefault_was: kind == SnippetKind::Template && tdefault && existing,
            tdefault_touched: false,
            ai: Default::default(),
            vars: Default::default(),
            big: None,
            _keys: keys,
            exact,
        });
        cx.notify();
    }

    /// A signature file of outlook picked and read: the editor opens with it, saving
    /// makes it a signature.
    pub(super) fn import_signature(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import signature").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read = cx
                .background_executor()
                .spawn(async move {
                    let (name, text) = crate::compose::sig_import::import_file(&path)?;
                    // drawn here once, off the screen thread; it is kept for the editor
                    crate::compose::sig_exact::drawn(&text)
                        .ok_or_else(|| anyhow::anyhow!("that signature could not be drawn"))?;
                    anyhow::Ok((name, text))
                })
                .await;
            let _ = this.update_in(cx, |s, window, cx| {
                match read {
                    Ok((name, text)) => s.edit_imported_signature(name, text, window, cx),
                    Err(e) => {
                        tracing::warn!("signature import: {e:#}");
                        s.notice = Some(tr!("Could not import the signature: {e}", e = e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn edit_imported_signature(
        &mut self,
        name: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_snippet(SnippetKind::Signature, None, window, cx);
        let Some(e) = self.snippet_edit.as_mut() else {
            return;
        };
        // a name that is free, the file name most often
        let taken = |n: &str| self.settings.mail.signatures.iter().any(|s| s.name == n);
        let free = (1..100)
            .map(|i| if i == 1 { name.clone() } else { format!("{name} {i}") })
            .find(|n| !taken(n))
            .unwrap_or(name);
        e.name.update(cx, |s, cx| s.set_value(free, window, cx));
        show_exact(&e.editor, &text, cx);
        e.exact = Some(text);
    }

    pub fn save_snippet(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.snippet_edit.as_ref() else {
            return;
        };
        let name = e.name.read(cx).value().trim().to_owned();
        let subject = e.subject.read(cx).value().trim().to_owned();
        // an outlook signature stays as it came while its picture is still there
        let kept = e.exact.as_ref().filter(|t| {
            let cid = crate::compose::sig_exact::cid_of(t);
            e.editor.read(cx).picture_ids().contains(&cid)
        });
        let (html, left) = match kept {
            Some(t) => (t.clone(), 0),
            // the pictures go in the text, a cid has no meaning outside one mail
            None => e.editor.read(cx).html_with_pictures(),
        };
        // a template keeps the 64 KB of a text, also with pictures: its list is
        // cleaned with that size at every start
        let fits = match e.kind {
            SnippetKind::Signature => settings::signature_fits(&html),
            SnippetKind::Template => html.len() <= settings::MAX_SNIPPET_BYTES,
        };
        let err = if name.is_empty() {
            Some(tr!("Give it a name"))
        } else if left > 0 {
            Some(tr!("A picture is too big to keep in it (2 MB at most)"))
        } else if !fits {
            Some(if kept.is_some() {
                tr!("That signature is too big (1 MB at most)")
            } else {
                tr!("That text is too long (64 KB at most, 1 MB with pictures)")
            })
        } else {
            let taken = match e.kind {
                SnippetKind::Signature => {
                    self.settings.mail.signatures.iter().any(|s| s.name == name)
                }
                SnippetKind::Template => {
                    self.settings.mail.templates.iter().any(|t| t.name == name)
                }
            };
            (taken && e.original.as_deref() != Some(name.as_str()))
                .then_some(tr!("That name is used already"))
        };
        if let Some(msg) = err {
            if let Some(e) = self.snippet_edit.as_mut() {
                e.error = Some(msg.into());
            }
            cx.notify();
            return;
        }
        let (kind, original, accounts) = (e.kind, e.original.clone(), e.accounts.clone());
        let (tkind, tsig) = (e.tkind, e.tsig.clone());
        let (on, was_on) = (e.tdefault, e.tdefault_was);
        self.update_settings(
            move |st| match kind {
                SnippetKind::Signature => {
                    let new = Signature {
                        name: name.clone(),
                        text: html,
                        accounts,
                    };
                    match original.and_then(|o| st.mail.signatures.iter().position(|s| s.name == o))
                    {
                        Some(i) => {
                            let old = st.mail.signatures[i].name.clone();
                            st.mail.signatures[i] = new;
                            // the default choices follow a rename
                            for d in [&mut st.mail.signature_new, &mut st.mail.signature_reply] {
                                if d.as_deref() == Some(old.as_str()) {
                                    *d = Some(name.clone());
                                }
                            }
                            for d in st.mail.signature_defaults.iter_mut() {
                                for x in [&mut d.new, &mut d.reply] {
                                    if x.as_deref() == Some(old.as_str()) {
                                        *x = Some(name.clone());
                                    }
                                }
                            }
                        }
                        None => st.mail.signatures.push(new),
                    }
                }
                SnippetKind::Template => {
                    let new = Template {
                        name: name.clone(),
                        subject,
                        body: html,
                        accounts,
                        kind: tkind,
                        signature: tsig,
                    };
                    let old = match original
                        .and_then(|o| st.mail.templates.iter().position(|t| t.name == o))
                    {
                        Some(i) => Some(std::mem::replace(&mut st.mail.templates[i], new.clone())),
                        None => {
                            st.mail.templates.push(new.clone());
                            None
                        }
                    };
                    // the box into the defaults table, a rename and a new kind go along
                    st.mail
                        .sync_template_default(old.as_ref(), &new, was_on, on);
                }
            },
            cx,
        );
        self.snippet_edit = None;
        self.notice = Some(tr!("Saved").into());
        cx.notify();
    }

    pub(super) fn snippet_editor(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let e = self.snippet_edit.as_ref()?;
        let popup = e.vars.auto.is_some();
        // dark mode: a dark page too when the mail window has one (same setting)
        let dark = p.bg.l < 0.5 && crate::compose::dark_page();
        e.editor.update(cx, |ed, cx| {
            ed.popup_open = popup;
            ed.set_dark(dark, cx);
        });
        let title = match (e.kind, e.original.is_some()) {
            (SnippetKind::Signature, false) => tr!("New signature"),
            (SnippetKind::Signature, true) => tr!("Edit signature"),
            (SnippetKind::Template, false) => tr!("New template"),
            (SnippetKind::Template, true) => tr!("Edit template"),
        };
        Some(
            v_flex()
                .gap_2()
                .p_4()
                .border_1()
                .border_color(p.border)
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                .child(Input::new(&e.name).small())
                .children((e.kind == SnippetKind::Template).then(|| Input::new(&e.subject).small()))
                .child(
                    // accounts, kind and signature on one line, wraps when narrow
                    h_flex()
                        .gap_3()
                        .items_center()
                        .flex_wrap()
                        .child(self.snippet_accounts(&e.accounts, p, cx))
                        .children(
                            (e.kind == SnippetKind::Template).then(|| self.template_options(cx)),
                        ),
                )
                .child(self.snippet_toolbar(e.kind, e.editor.clone(), p, cx))
                .children(self.snippet_ai_box(p, cx))
                .child(
                    div()
                        .relative()
                        .h(px(220.))
                        .p_2()
                        // the page follows the theme like the mail window does
                        .map(|d| {
                            if dark {
                                d.bg(gpui::rgb(0x1e1e1e)).text_color(p.text)
                            } else {
                                d.bg(gpui::white()).text_color(gpui::black())
                            }
                        })
                        .border_1()
                        .border_color(p.border)
                        // a long template scrolls in the box, it drew over the preview
                        .overflow_y_scrollbar()
                        // the autocomplete gets the arrows, Enter, Tab and Escape first
                        .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                            if crate::tvars::ui::auto_key(this, &ev.keystroke.key, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        .child(e.editor.clone())
                        .children(crate::tvars::ui::layer(&e.vars)),
                )
                .children(self.snippet_preview(p, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(tr!("Saved as HTML, it goes into the mail like this.")),
                )
                .children(
                    e.error
                        .clone()
                        .map(|m| div().text_sm().text_color(p.danger).child(m)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .children((e.kind == SnippetKind::Template).then(|| {
                            Button::new("snip-preview")
                                .label(tr!("Preview"))
                                .icon(gpui_kit::assets::IconName::Eye)
                                .small()
                                .outline()
                                .tooltip(tr!("The template filled in, as the mail would look"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.open_template_preview(cx)),
                                )
                        }))
                        .child(div().flex_1())
                        .child(
                            Button::new("snip-cancel")
                                .label(tr!("Cancel"))
                                .small()
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.snippet_edit = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("snip-save")
                                .label(tr!("Save"))
                                .small()
                                .primary()
                                .on_click(cx.listener(|this, _, _, cx| this.save_snippet(cx))),
                        ),
                ),
        )
    }

    /// The formatting bar, the same buttons as the mail window. Always one line: when
    /// the settings window gets narrow the labels go and the rarer buttons move into
    /// menus, it wrapped "Normal" onto a second line before.
    fn snippet_toolbar(
        &self,
        kind: SnippetKind,
        editor: gpui::Entity<RichEditor>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let level = bar_level(crate::ribbon::width());
        let labeled = matches!(level, BarLevel::Full | BarLevel::Mid);
        let f = crate::compose::format_parts_for(editor, cx);
        let group = |items: Vec<gpui::AnyElement>| crate::ribbon::group(items, p);
        // the variable button first: at the end it fell off in a small window
        // the variable and AI buttons share one group, a group line less
        let first: Vec<gpui::AnyElement> = (kind == SnippetKind::Template)
            .then(|| self.snippet_var_button(labeled, cx).into_any_element())
            .into_iter()
            .chain(std::iter::once(
                self.snippet_ai_button(labeled, cx).into_any_element(),
            ))
            .collect();
        let mut bar = crate::ribbon::strip(p)
            .mx_0()
            .child(group(first))
            .child(group(vec![f.font, f.size, f.style]));
        bar = match level {
            BarLevel::Full => bar
                .child(group(vec![
                    f.bold,
                    f.italic,
                    f.underline,
                    f.strike,
                    f.highlight,
                    f.color,
                    f.clear,
                ]))
                .child(group(vec![
                    f.bullets, f.numbers, f.outdent, f.indent, f.quote,
                ]))
                .child(group(vec![
                    f.align_left,
                    f.align_center,
                    f.align_right,
                    f.align_justify,
                ])),
            BarLevel::Mid | BarLevel::Compact => bar
                .child(group(vec![
                    f.bold,
                    f.italic,
                    f.underline,
                    f.strike,
                    f.highlight,
                    f.color,
                    f.clear,
                ]))
                .child(group(vec![
                    f.bullets, f.numbers, f.outdent, f.indent, f.quote,
                ]))
                .child(group(vec![f.align_menu])),
            BarLevel::Narrow => bar
                .child(group(vec![
                    f.bold,
                    f.italic,
                    f.underline,
                    f.highlight,
                    f.color,
                ]))
                .child(group(vec![f.align_menu, f.more])),
        };
        bar
    }

    /// "Accounts": all accounts, or the ones picked. One button with a list to tick, so it
    /// stays one line with many accounts (with one account: nothing).
    fn snippet_accounts(&self, picked: &[String], p: &Palette, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let ids = self.ordered_accounts();
        if ids.len() < 2 {
            return div();
        }
        let names: Vec<(String, String)> = ids
            .into_iter()
            .map(|id| {
                let name = self.account_name(&id);
                (id, name)
            })
            .collect();
        let label = if picked.is_empty() {
            tr!("All accounts").to_owned()
        } else {
            let chosen: Vec<&str> = names
                .iter()
                .filter(|(id, _)| picked.contains(id))
                .map(|(_, n)| n.as_str())
                .collect();
            match chosen.len() {
                0 => tr!("All accounts").to_owned(),
                1..=2 => chosen.join(", "),
                n => tr!("{names} and {n} more", names = chosen[..2].join(", "), n = n - 2),
            }
        };
        let this = cx.entity().downgrade();
        let picked = picked.to_vec();
        let pick = Button::new("snip-accounts")
            .label(label)
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                // many accounts: the list scrolls
                let mut menu = menu.max_h(px(320.)).scrollable(true);
                let t = this.clone();
                menu = menu
                    .item(
                        PopupMenuItem::new(tr!("All accounts"))
                            .checked(picked.is_empty())
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |s, cx| {
                                    if let Some(e) = s.snippet_edit.as_mut() {
                                        e.accounts.clear();
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                    .separator();
                for (id, name) in &names {
                    let (t, id) = (this.clone(), id.clone());
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(picked.contains(&id))
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |s, cx| {
                                    if let Some(e) = s.snippet_edit.as_mut() {
                                        match e.accounts.iter().position(|a| *a == id) {
                                            Some(k) => {
                                                e.accounts.remove(k);
                                            }
                                            None => e.accounts.push(id.clone()),
                                        }
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        h_flex()
            .gap_2()
            .items_center()
            .child(div().text_sm().text_color(p.muted).child(tr!("Accounts")))
            .child(pick)
    }
}

/// How much of the formatting bar fits beside each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarLevel {
    /// everything with labels
    Full,
    /// align as a menu
    Mid,
    /// no labels on the variable and AI buttons either
    Compact,
    /// lists and the rarer buttons in a "more" menu too
    Narrow,
}

/// The settings window is at most 1280 wide with its 230 px side list, so the bar gets
/// what the window width leaves. Before the first frame (width 0): the small one.
/// The drawn picture of an outlook signature in the editor, it can not be changed
/// there, only removed.
fn show_exact(editor: &Entity<RichEditor>, text: &str, cx: &mut Context<Shell>) {
    let pic = crate::compose::sig_exact::picture(text);
    editor.update(cx, |e, cx| {
        e.set_doc(crate::compose::snippet_doc(text), cx);
        if let Some((cid, p)) = pic {
            e.add_picture(&cid, p);
        }
        cx.notify();
    });
}

fn bar_level(window_w: f32) -> BarLevel {
    if window_w >= 1700. {
        BarLevel::Full
    } else if window_w >= 1400. {
        BarLevel::Mid
    } else if window_w >= 1250. {
        BarLevel::Compact
    } else {
        BarLevel::Narrow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_level_follows_the_window() {
        assert_eq!(bar_level(1920.), BarLevel::Full);
        assert_eq!(bar_level(1600.), BarLevel::Mid);
        assert_eq!(bar_level(1300.), BarLevel::Compact);
        assert_eq!(bar_level(1100.), BarLevel::Narrow);
        assert_eq!(bar_level(0.), BarLevel::Narrow);
        assert_eq!(bar_level(f32::NAN), BarLevel::Narrow);
    }
}
