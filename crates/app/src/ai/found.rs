// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The found mails an answer is about, as rows under it that open the mail. The
//! assistant only gives their numbers ([[3]]), it can never point to something else.

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_kit::component::{h_flex, v_flex};
use lang::tr;
use outlook_core::MessageSummary;

use crate::row_owner::{Target, real_id};
use crate::state::Shell;
use crate::theme::Palette;

/// Goes with the question, so the answer tells which mails it means.
pub(crate) const ASK_NUMBERS: &str = "After each mail you name, write its number from the \
    list between double square brackets, like [[3]]. Write nothing else between them.";

/// A mail of the list the assistant got.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundMail(pub(crate) Target);

/// The answer with (1), (2) for the mails it names, and those mails in that order, each
/// one once. What is no number of the list stays as it is. Round brackets: a square one
/// can be a link in markdown.
pub(crate) fn cited(answer: &str, list: &[FoundMail]) -> (String, Vec<FoundMail>) {
    let mut text = String::with_capacity(answer.len());
    let mut picked: Vec<usize> = Vec::new();
    let mut rest = answer;
    while let Some(at) = rest.find("[[") {
        let (before, mark) = rest.split_at(at);
        text.push_str(before);
        let Some((numbers, after)) = numbers(&mark[2..], list.len()) else {
            // one sign on, "[[[3]]" still has a number in it
            text.push('[');
            rest = &mark[1..];
            continue;
        };
        let shown: Vec<String> = numbers
            .into_iter()
            .map(|i| {
                let place = picked.iter().position(|p| *p == i).unwrap_or_else(|| {
                    picked.push(i);
                    picked.len() - 1
                });
                (place + 1).to_string()
            })
            .collect();
        // "[Planning](1)" would be a link, and the number is not seen then
        if text.ends_with(']') {
            text.push(' ');
        }
        text.push_str(&format!("({})", shown.join(", ")));
        rest = after;
    }
    text.push_str(rest);
    (text, picked.into_iter().map(|i| list[i].clone()).collect())
}

/// "3]] and" or "3, 4]] and" as places in a list of `len`, and what comes after it.
fn numbers(text: &str, len: usize) -> Option<(Vec<usize>, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit() && !matches!(c, ',' | ' '))?;
    let after = text[end..].strip_prefix("]]")?;
    let places = text[..end]
        .split(',')
        .map(|n| n.trim().parse::<usize>().ok().filter(|n| (1..=len).contains(n)).map(|n| n - 1))
        .collect::<Option<Vec<_>>>()?;
    Some((places, after))
}

/// The rows of the search list that are the named mails, with their number in the answer.
/// A mail that is not in that list anymore (moved, deleted, other search) has no row.
fn rows_in<'a>(
    cited: &[FoundMail],
    hits: &'a [MessageSummary],
    target_of: impl Fn(&str) -> Target,
) -> Vec<(usize, &'a MessageSummary)> {
    let hits: Vec<(Target, &MessageSummary)> = hits.iter().map(|m| (target_of(&m.id), m)).collect();
    cited
        .iter()
        .enumerate()
        .filter_map(|(i, c)| hits.iter().find(|(t, _)| *t == c.0).map(|(_, m)| (i + 1, *m)))
        .collect()
}

impl super::AiState {
    /// An answer about `list`, the mails it names go under it.
    pub(crate) fn show_found(&mut self, answer: &str, list: &[FoundMail]) {
        let (text, mails) = cited(answer, list);
        self.answer = Some(text.trim().to_owned());
        self.cited = mails;
    }
}

impl Shell {
    /// The same as a click on this row in the search list.
    fn open_cited(&mut self, row: &str, cx: &mut Context<Self>) {
        // never open_message: when the mail is gone that looks for the id in the other
        // accounts, and pop ids are the same in more of them
        if self.open_hit_of_other(row, cx) {
            // its account is open now, with the mail
        } else if self.account_of_mail(row) == self.active_id {
            self.open_message_here(real_id(row).to_owned(), cx);
        } else {
            // the account is removed while its hits were still in the list
            self.notice = Some(lang::text(crate::row_owner::ACCOUNT_GONE).into());
        }
        cx.notify();
    }

    /// The rows under the answer, while the search is still there.
    pub(super) fn cited_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.ai.cited.is_empty() || self.view != crate::state::View::Mail {
            return None;
        }
        let rows = rows_in(&self.ai.cited, self.search_results.as_deref()?, |id| self.target_of(id));
        if rows.is_empty() {
            return None;
        }
        let fmt = self.settings.regional.day_and_time();
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(n, m)| {
                let id = m.id.clone();
                let from = if m.from.is_empty() { &m.from_address } else { &m.from };
                let subject = if m.subject.is_empty() { tr!("(no subject)") } else { &m.subject };
                v_flex()
                    .id(("ai-cited", n))
                    .px_2()
                    .py_1()
                    .border_1()
                    .border_color(p.border)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.selected))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_cited(&id, cx)))
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .text_color(p.muted)
                            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(format!("({n}) {from}"))))
                            .child(div().flex_none().child(crate::views::list::short_date(m.received, fmt))),
                    )
                    .child(div().text_sm().truncate().child(SharedString::from(subject.to_owned())))
            })
            .collect();
        Some(
            v_flex()
                .gap_1()
                .child(div().text_xs().text_color(p.muted).child(tr!("Mails in this answer, click to open")))
                .children(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(account: &str, id: &str) -> Target {
        Target { account: account.into(), id: id.into() }
    }

    fn ids(answer: &str) -> (String, Vec<String>) {
        let list: Vec<_> = (1..=4).map(|i| FoundMail(target("a", &format!("m{i}")))).collect();
        let (t, m) = cited(answer, &list);
        (t, m.into_iter().map(|m| m.0.id).collect())
    }

    #[test]
    fn numbers_become_mails() {
        assert_eq!(ids("**10:11** [[3]], [[1]] and [[3]]."), ("**10:11** (1), (2) and (1).".into(), vec!["m3".into(), "m1".into()]));
        assert_eq!(ids("x [[2, 4]][[2]]"), ("x (1, 2)(1)".into(), vec!["m2".into(), "m4".into()]));
        assert_eq!(ids("[Planning][[3]]"), ("[Planning] (1)".into(), vec!["m3".into()]));
        assert_eq!(ids("[[[3]]"), ("[(1)".into(), vec!["m3".into()]));
    }

    #[test]
    fn what_is_no_number_of_the_list_stays_text() {
        for t in ["none", "[[0]]", "[[5]]", "[[a]]", "[[]]", "[[1", "[[1]", "[[1,]]", "[3]", "[[99999999999999999999999]]", "é[[é]]"] {
            assert_eq!(ids(t), (t.to_owned(), vec![]), "{t}");
        }
    }

    #[test]
    fn a_row_is_the_mail_of_the_right_account_or_none() {
        let hit = |id: &str| MessageSummary { id: id.into(), ..Default::default() };
        // pop ids: both accounts have a mail 7
        let hits = [hit("7"), hit("b/7"), hit("b/9")];
        let of = |row: &str| row.split_once('/').map_or_else(|| target("a", row), |(a, id)| target(a, id));
        let rows = |c: &[FoundMail], h: &[MessageSummary]| -> Vec<(usize, String)> {
            rows_in(c, h, of).into_iter().map(|(n, m)| (n, m.id.clone())).collect()
        };
        let named = [FoundMail(target("b", "9")), FoundMail(target("a", "7"))];
        assert_eq!(rows(&named, &hits), [(1, "b/9".to_owned()), (2, "7".to_owned())]);
        // the own 7 is deleted: no row, not the 7 of the other account
        assert_eq!(rows(&named, &hits[1..]), [(1, "b/9".to_owned())]);
    }
}
