// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The "New search folder" popup: pick a template (grouped like outlook), fill in its
//! one value when it needs one, pick the account, OK.

use lang::{tk, tr};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use settings::{SearchFolder, SearchInput, SearchKind};

use crate::search_folders::{default_name, kind_on_server, server_account};
use crate::state::Shell;
use crate::theme::Palette;

const CARD_W: f32 = 760.;
/// the list of templates at the left of the dialog
const LIST_W: f32 = 290.;
const BODY_H: f32 = 420.;

const GROUPS: [(&str, &[SearchKind]); 3] = [
    (
        tk!("Reading mail"),
        &[
            SearchKind::Unread,
            SearchKind::Flagged,
            SearchKind::UnreadOrFlagged,
            SearchKind::Important,
        ],
    ),
    (
        tk!("Mail from people"),
        &[SearchKind::FromPeople, SearchKind::ToMe],
    ),
    (
        tk!("Organizing mail"),
        &[
            SearchKind::Categorized,
            SearchKind::Large,
            SearchKind::Old,
            SearchKind::Attachments,
            SearchKind::Words,
        ],
    ),
];

pub struct NewSearchFolder {
    pub kind: SearchKind,
    pub account: String,
    /// the one value of the template, only used when it needs one
    pub input: Entity<InputState>,
    pub error: Option<String>,
}

fn label(kind: SearchKind) -> &'static str {
    match kind {
        SearchKind::Unread => tr!("Unread mail"),
        SearchKind::Flagged => tr!("Mail flagged for follow up"),
        SearchKind::UnreadOrFlagged => tr!("Mail either unread or flagged for follow up"),
        SearchKind::Important => tr!("Important mail"),
        SearchKind::FromPeople => tr!("Mail from specific people"),
        SearchKind::ToMe => tr!("Mail sent directly to me"),
        SearchKind::Categorized => tr!("Categorized mail"),
        SearchKind::Large => tr!("Large mail"),
        SearchKind::Old => tr!("Old mail"),
        SearchKind::Attachments => tr!("Mail with attachments"),
        SearchKind::Words => tr!("Mail with specific words"),
    }
}

fn icon(kind: SearchKind) -> IconName {
    match kind {
        SearchKind::Unread => IconName::MailBadge,
        SearchKind::Flagged => IconName::Flag,
        SearchKind::UnreadOrFlagged => IconName::MailOpen,
        SearchKind::Important => IconName::TriangleAlert,
        SearchKind::FromPeople => IconName::Users,
        SearchKind::ToMe => IconName::AtSign,
        SearchKind::Categorized => IconName::Tag,
        SearchKind::Large => IconName::Download,
        SearchKind::Old => IconName::Clock,
        SearchKind::Attachments => IconName::Paperclip,
        SearchKind::Words => IconName::Search,
    }
}

/// one line under the title at the right: what lands in the folder
fn about(kind: SearchKind) -> &'static str {
    match kind {
        SearchKind::Unread => tr!("Every mail you did not read yet, from all folders."),
        SearchKind::Flagged => tr!("Mail with a follow up flag, so nothing you flagged gets lost."),
        SearchKind::UnreadOrFlagged => tr!("Unread mail and flagged mail together in one list."),
        SearchKind::Important => tr!("Mail the sender marked as high importance."),
        SearchKind::FromPeople => tr!("All mail from the people you name, wherever it was filed."),
        SearchKind::ToMe => tr!("Mail with you in To, not in Cc and not sent to a group."),
        SearchKind::Categorized => tr!("Mail that has one or more categories."),
        SearchKind::Large => tr!("Mail above a size, handy to free up space."),
        SearchKind::Old => tr!("Mail older than a number of days, to clean up or archive."),
        SearchKind::Attachments => tr!("Every mail that has files attached."),
        SearchKind::Words => tr!("Mail with the words or phrases you give."),
    }
}

/// (what is asked, placeholder, start value)
fn input_text(need: SearchInput) -> (&'static str, &'static str, &'static str) {
    match need {
        SearchInput::Addresses => (
            tr!("Show mail from these addresses"),
            "ann@example.com, bob@example.com",
            "",
        ),
        SearchInput::Words => (
            tr!("Show mail with these words or phrases, split with commas"),
            "budget, project plan",
            "",
        ),
        SearchInput::Kilobytes => (tr!("Show mail larger than (KB)"), "100", "100"),
        SearchInput::Days => (tr!("Show mail older than (days)"), "365", "365"),
    }
}

/// The typed value checked for the template: (terms, number) or what is wrong.
pub(crate) fn parse_input(kind: SearchKind, text: &str) -> Result<(Vec<String>, u32), String> {
    let list = |t: &str| -> Vec<String> {
        t.split([',', ';', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let number = |max: u32, what: &str| -> Result<u32, String> {
        match text.trim().parse::<u32>() {
            Ok(n) if (1..=max).contains(&n) => Ok(n),
            _ => Err(tr!("Type a number of {what} from 1 to {max}", what = what, max = max)),
        }
    };
    match kind.needs() {
        None => Ok((Vec::new(), 0)),
        Some(SearchInput::Addresses) => {
            // addresses may also be split with spaces
            let all: Vec<String> = text
                .split([',', ';', ' ', '\n', '\t'])
                .map(|a| a.trim().to_lowercase())
                .filter(|a| !a.is_empty())
                .collect();
            if all.is_empty() {
                return Err(tr!("Type at least one mail address").into());
            }
            if all.len() > settings::MAX_SEARCH_TERMS {
                return Err(tr!("At most {max} addresses", max = settings::MAX_SEARCH_TERMS));
            }
            if let Some(bad) = all.iter().find(|a| !settings::valid_search_address(a)) {
                return Err(tr!("{bad} is not a mail address", bad = bad));
            }
            Ok((all, 0))
        }
        Some(SearchInput::Words) => {
            let all = list(text);
            if all.is_empty() {
                return Err(tr!("Type at least one word").into());
            }
            if all.len() > settings::MAX_SEARCH_TERMS {
                return Err(tr!("At most {max} words", max = settings::MAX_SEARCH_TERMS));
            }
            if all.iter().any(|w| !settings::valid_search_word(w)) {
                return Err(tr!(
                    "A word can be at most {max} characters", max = settings::MAX_SEARCH_WORD));
            }
            Ok((all, 0))
        }
        Some(SearchInput::Kilobytes) => Ok((Vec::new(), number(settings::MAX_SEARCH_KB, "KB")?)),
        Some(SearchInput::Days) => Ok((Vec::new(), number(settings::MAX_SEARCH_DAYS, tr!("days"))?)),
    }
}

fn new_input(kind: SearchKind, window: &mut Window, cx: &mut Context<Shell>) -> Entity<InputState> {
    let (_, placeholder, start) = kind.needs().map_or(("", "", ""), input_text);
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(start)
    })
}

impl Shell {
    /// Open the popup, the account given is chosen.
    pub(crate) fn open_search_folder_dialog(
        &mut self,
        account: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.needs_account(tr!("New search folder"), cx) {
            return;
        }
        let kind = SearchKind::Unread;
        self.search_folders.dialog = Some(NewSearchFolder {
            kind,
            account: account.to_owned(),
            input: new_input(kind, window, cx),
            error: None,
        });
        cx.notify();
    }

    fn pick_search_kind(&mut self, kind: SearchKind, window: &mut Window, cx: &mut Context<Self>) {
        let input = new_input(kind, window, cx);
        if kind.needs().is_some() {
            input.update(cx, |s, cx| s.focus(window, cx));
        }
        if let Some(d) = &mut self.search_folders.dialog {
            d.kind = kind;
            d.input = input;
            d.error = None;
        }
        cx.notify();
    }

    pub(crate) fn answer_search_folder(&mut self, ok: bool, cx: &mut Context<Self>) {
        if !ok {
            self.search_folders.dialog = None;
            cx.notify();
            return;
        }
        let Some(d) = &self.search_folders.dialog else {
            return;
        };
        let (kind, account) = (d.kind, d.account.clone());
        let text = d.input.read(cx).value().to_string();
        match parse_input(kind, &text) {
            Err(e) => {
                if let Some(d) = &mut self.search_folders.dialog {
                    d.error = Some(e);
                }
            }
            Ok((terms, number)) => {
                self.search_folders.dialog = None;
                let def = SearchFolder {
                    account,
                    name: default_name(kind, &terms, number),
                    kind: kind.key().into(),
                    terms,
                    number,
                    ..Default::default()
                };
                self.create_search_folder(def, cx);
            }
        }
        cx.notify();
    }

    /// The accounts a search folder can be made for, the chosen one first in the list
    /// order of the pane.
    fn search_accounts(&self) -> Vec<(String, String)> {
        self.ordered_accounts()
            .into_iter()
            .filter(|id| !self.hidden_account(id))
            .map(|id| {
                let name = self.account_name(&id);
                (id, name)
            })
            .collect()
    }

    /// The popup over the main window, None when it is not open.
    pub(crate) fn search_folder_dialog_layer(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let d = self.search_folders.dialog.as_ref()?;
        let head = v_flex()
            .gap_1()
            .px_6()
            .pt_5()
            .pb_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr!("New search folder")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Pick what the folder shows. The mails stay in their own folders.")),
            );
        // the templates at the left, in their groups, scrolls on its own
        let mut templates = v_flex().py_2();
        for (title, kinds) in GROUPS {
            templates = templates.child(
                div()
                    .px_4()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(lang::text(title).to_uppercase()),
            );
            for kind in kinds {
                templates = templates.child(template_row(*kind, d.kind == *kind, p, cx));
            }
        }
        let list = div()
            .id("sf-list")
            .w(crate::theme::spx(LIST_W))
            .flex_none()
            .h_full()
            .bg(p.raised)
            .border_r_1()
            .border_color(p.border)
            .overflow_y_scrollbar()
            .child(templates);
        let value = d.kind.needs().map(|need| {
            v_flex()
                .gap_1p5()
                .child(div().text_sm().font_weight(gpui::FontWeight::MEDIUM).child(input_text(need).0))
                .child(Input::new(&d.input))
        });
        // one button with a list, a row of chips ran off the dialog with many accounts
        let ids: Vec<String> = self.search_accounts().into_iter().map(|(id, _)| id).collect();
        let pick: crate::account_menu::OnPick = std::rc::Rc::new(|this, id, cx| {
            if let Some(d) = &mut this.search_folders.dialog {
                d.account = id;
            }
            cx.notify();
        });
        let accounts = match self.account_menu("sf-account", &ids, &d.account, pick, p, cx) {
            Some(b) => h_flex().child(b),
            None => h_flex().text_sm().child(self.account_name(&d.account)),
        };
        let on_server = kind_on_server(d.kind) && server_account(&self.kind_of(&d.account));
        let where_note = match (on_server, d.kind) {
            (true, SearchKind::Words) => {
                tr!("Made on the server, Outlook shows it too. The server searches the subject only.")
            }
            (true, _) => tr!("Made on the server, Outlook shows it too."),
            (false, _) => tr!("Searches the mail cached on this computer."),
        };
        // the chosen template: its name and what it does, then its settings
        let chosen = v_flex()
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(label(d.kind)))
            .child(div().text_sm().text_color(p.muted).child(about(d.kind)));
        let options = v_flex()
            .flex_1()
            .min_w_0()
            .gap_5()
            .p_6()
            .child(chosen)
            .child(div().border_t_1().border_color(p.border))
            .children(value)
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(tr!("Search mail in")),
                    )
                    .child(accounts),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(p.muted)
                    .child(
                        gpui_kit::component::Icon::new(if on_server {
                            IconName::Globe
                        } else {
                            IconName::Info
                        })
                        .size(px(13.)),
                    )
                    .child(where_note),
            )
            .children(
                d.error
                    .clone()
                    .map(|e| div().text_sm().text_color(p.danger).child(e)),
            );
        let body = h_flex()
            .h(px(BODY_H))
            .items_start()
            .border_t_1()
            .border_color(p.border)
            .child(list)
            .child(options);
        let footer = h_flex()
            .px_6()
            .py_3()
            .gap_2()
            .justify_end()
            .bg(p.raised)
            .border_t_1()
            .border_color(p.border)
            .child(
                Button::new("sf-cancel")
                    .outline()
                    .label(tr!("Cancel"))
                    .min_w(crate::theme::spx(96.))
                    .on_click(cx.listener(|this, _, _, cx| this.answer_search_folder(false, cx))),
            )
            .child(
                Button::new("sf-ok")
                    .label("OK")
                    .primary()
                    .min_w(crate::theme::spx(96.))
                    .disabled(self.search_folders.creating)
                    .on_click(cx.listener(|this, _, _, cx| this.answer_search_folder(true, cx))),
            );
        let card = crate::dialog::popup("sf-card", CARD_W, p)
            .child(head)
            .child(body)
            .child(footer);
        let layer = div()
            .id("sf-layer")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0., 0., 0., 0.35))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| this.answer_search_folder(false, cx)))
            .child(card);
        // Esc and Enter, and no mail shortcuts trough it
        Some(
            self.modal_keys(layer, crate::modal::Modal::SearchFolder, cx)
                .into_any_element(),
        )
    }
}

/// One template, a thin accent line on the left when chosen.
fn template_row(
    kind: SearchKind,
    chosen: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl gpui::IntoElement {
    let hover = p.surface;
    h_flex()
        .id(SharedString::from(format!("sf-kind-{}", kind.key())))
        .gap_2p5()
        .items_center()
        .pl_4()
        .pr_3()
        .py_1p5()
        .border_l_2()
        .border_color(if chosen {
            p.accent
        } else {
            gpui::transparent_black()
        })
        .when(chosen, |d| d.bg(p.selected))
        .text_sm()
        .text_color(if chosen { p.text } else { p.muted })
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(gpui_kit::component::Icon::new(icon(kind)).size(px(15.)))
        // wraps in stead of "...for fol...", the longest one did not fit the column
        .child(div().flex_1().min_w_0().child(label(kind)))
        .on_click(cx.listener(move |this, _, window, cx| this.pick_search_kind(kind, window, cx)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values_are_checked() {
        assert_eq!(
            parse_input(SearchKind::FromPeople, " Ann@X.com; bob@y.org ")
                .unwrap()
                .0,
            vec!["ann@x.com", "bob@y.org"]
        );
        assert!(parse_input(SearchKind::FromPeople, "ann").is_err());
        assert!(parse_input(SearchKind::FromPeople, "a'b@x.com").is_err());
        assert!(parse_input(SearchKind::FromPeople, "").is_err());
        assert_eq!(
            parse_input(SearchKind::Words, "budget, project plan")
                .unwrap()
                .0,
            vec!["budget", "project plan"]
        );
        assert!(parse_input(SearchKind::Words, " , ").is_err());
        assert_eq!(parse_input(SearchKind::Large, " 250 ").unwrap().1, 250);
        assert!(parse_input(SearchKind::Large, "0").is_err());
        assert!(parse_input(SearchKind::Old, "-5").is_err());
        assert!(parse_input(SearchKind::Old, "abc").is_err());
        assert_eq!(
            parse_input(SearchKind::Unread, "ignored").unwrap(),
            (Vec::new(), 0)
        );
    }
}
