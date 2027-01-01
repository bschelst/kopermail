// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The description in the event form. The events of the calendar only have the start of it,
//! and saving that after one changed word cut the rest off. So the whole text is asked when
//! the form opens, and until it is there the field can not be changed.

use lang::tr;
use gpui::Context;
use mail::calendar::Event;
use richtext::{Block, Doc};

use super::teams::{TEAMS_CUT, description_seed, plain_to_html};
use crate::state::Shell;

/// Is the description in the form the whole one?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DescState {
    Whole,
    Loading,
    /// could not be read: the one on the server stays as it is
    Missing,
}

impl DescState {
    /// Shown in the place of the editor.
    pub(super) fn note(self) -> Option<&'static str> {
        match self {
            Self::Whole => None,
            Self::Loading => Some(tr!("Loading the description...")),
            Self::Missing => Some(tr!("The description could not be read. It stays as it is when you save.")),
        }
    }

    /// On save: leave the description on the server alone.
    pub(super) fn keeps(self, editing: bool, unchanged: bool) -> bool {
        editing && (self != Self::Whole || unchanged)
    }
}

/// The words that are in the teams block in every language.
const TEAMS_MARKS: [&str; 3] = ["microsoft teams", "teams.microsoft.com", "teams.live.com"];

/// Without the teams block, the server makes a new one. Only what is between the lines of
/// underscores and is about teams goes: people type such a line too, their text stays.
fn without_teams(mut doc: Doc) -> Doc {
    let is_line = |b: &Block| b.cell.is_none() && b.text().trim_start().starts_with(TEAMS_CUT);
    let lines: Vec<usize> = (0..doc.blocks.len()).filter(|i| is_line(&doc.blocks[*i])).collect();
    let block = lines.iter().enumerate().find_map(|(n, &from)| {
        let next = lines.get(n + 1).copied();
        let to = next.unwrap_or(doc.blocks.len());
        let teams = doc.blocks[from..to].iter().any(|b| {
            let text = b.text().to_lowercase();
            TEAMS_MARKS.iter().any(|m| text.contains(m))
        });
        // the closing line goes along
        teams.then(|| from..next.map_or(to, |n| n + 1))
    });
    if let Some(range) = block {
        doc.blocks.drain(range);
    }
    if doc.blocks.is_empty() { Doc::new() } else { doc }
}

fn plain_doc(text: &str) -> Doc {
    richtext::from_html(&plain_to_html(text))
}

impl Shell {
    /// The description of `e` in the form that is open now. `copy`: the form makes a new
    /// event out of it, else it changes this one.
    pub(super) fn load_description(&mut self, e: &Event, copy: bool, cx: &mut Context<Self>) {
        // the demo has nothing more than this
        if self.demo {
            self.set_description(plain_doc(&description_seed(&e.preview)), cx);
            return;
        }
        if crate::caldav::is_dav(&e.calendar_id) {
            // caldav is here already, whole. No server makes a new teams block there
            // a copy is of this one, a change is for the whole series
            match self.dav_description(e, copy) {
                Some(t) => self.set_description(plain_doc(&t), cx),
                None => self.no_description(e, copy, cx),
            }
            return;
        }
        let Some(handle) = self.event_handle(&e.calendar_id) else {
            self.no_description(e, copy, cx);
            return;
        };
        let Some(f) = self.cal.form.as_mut() else {
            return;
        };
        f.desc_state = DescState::Loading;
        // an other form can be open by the time of the answer
        let form = f.description.entity_id();
        let online = e.online_meeting_url.is_some();
        let e = e.clone();
        let id = e.id.clone();
        let task = self.rt.spawn(async move { mail::calendar::event_body(&handle, &id).await });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            let _ = this.update(cx, |shell, cx| {
                if shell.cal.form.as_ref().is_none_or(|f| f.description.entity_id() != form) {
                    return;
                }
                match got {
                    Ok(Ok(html)) => {
                        let doc = richtext::from_html(&html);
                        shell.set_description(if online { without_teams(doc) } else { doc }, cx);
                    }
                    Ok(Err(err)) => {
                        tracing::warn!("calendar: {err:#}");
                        shell.no_description(&e, copy, cx);
                    }
                    Err(err) => {
                        tracing::error!("calendar: reading a description crashed: {err}");
                        shell.no_description(&e, copy, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// The text of a caldav event, of this one (`own`) or of its series.
    pub(super) fn dav_description(&self, e: &Event, own: bool) -> Option<String> {
        let (_, item) = self.dav_item_of(&e.id)?;
        let own = own.then(|| dav::ical::description_at(&item.data, e.start, crate::caldav::local_tz()));
        own.flatten().or_else(|| dav::ical::master(&item.data).map(|m| m.description))
    }

    fn set_description(&mut self, doc: Doc, cx: &mut Context<Self>) {
        if let Some(f) = self.cal.form.as_mut() {
            f.description.update(cx, |d, cx| d.set_doc(doc, cx));
            f.desc_start = f.description.read(cx).text().trim().to_owned();
            f.desc_state = DescState::Whole;
        }
        cx.notify();
    }

    /// A copy can go on with the start of the text, that is said. A change can not.
    fn no_description(&mut self, e: &Event, copy: bool, cx: &mut Context<Self>) {
        if copy {
            self.set_description(plain_doc(&description_seed(&e.preview)), cx);
        }
        if let Some(f) = self.cal.form.as_mut() {
            if copy {
                f.error = Some(tr!("Only the start of the description could be read, check it before you save").into());
            } else {
                f.desc_state = DescState::Missing;
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_that_is_not_whole_is_never_saved_over_the_old_one() {
        for state in [DescState::Loading, DescState::Missing] {
            assert!(state.keeps(true, false) && state.keeps(true, true), "{state:?}");
            assert!(state.note().is_some());
        }
        assert!(DescState::Whole.keeps(true, true));
        assert!(!DescState::Whole.keeps(true, false));
        // a new event has nothing on the server
        assert!(!DescState::Whole.keeps(false, true));
    }

    #[test]
    fn a_long_description_stays_whole_and_only_the_teams_block_goes() {
        let long = "word ".repeat(400);
        let html = format!("<p><b>Agenda</b></p><p>{long}</p><p>{}</p><p>Microsoft Teams meeting</p><p>Join the meeting</p>", "_".repeat(80));
        let text = without_teams(richtext::from_html(&html)).blocks.iter().map(|b| b.text()).collect::<Vec<_>>().join("\n");
        assert!(text.starts_with("Agenda\n") && text.contains(long.trim()), "{} chars", text.len());
        assert!(!text.contains("Join the meeting"));
        // nothing but the block: an empty text, not a doc without lines
        let only = format!("<p>{}</p><p>Microsoft Teams</p>", "_".repeat(80));
        assert!(!without_teams(richtext::from_html(&only)).blocks.is_empty());
    }

    #[test]
    fn a_line_of_underscores_of_the_user_cuts_nothing() {
        let line = "_".repeat(40);
        let text = |html: &str| without_teams(richtext::from_html(html)).blocks.iter().map(|b| b.text()).collect::<Vec<_>>().join("|");
        assert_eq!(text(&format!("<p>one</p><p>{line}</p><p>two</p>")), format!("one|{line}|two"));
        // before and after the block of teams
        let html = format!("<p>one</p><p>{line}</p><p>two</p><p>{line}</p><p>Microsoft Teams</p><p>Join</p><p>{line}</p><p>three</p>");
        assert_eq!(text(&html), format!("one|{line}|two|three"));
    }
}
