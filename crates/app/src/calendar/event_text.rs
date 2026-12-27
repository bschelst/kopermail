// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The text in the panel of an open event. The list of events has only the start of it,
//! so the whole one is asked when the panel opens. Till it is there the start shows.

use gpui::Context;
use mail::calendar::Event;

use super::clean_preview;
use crate::state::Shell;

/// the server cuts the start of the text at 255 characters
const PREVIEW_CUT: usize = 250;
/// more than this is not drawn, Edit has the rest
const MAX_SHOWN: usize = 20_000;
/// a row of this many underscores is a line of a teams invite, no text
const LINE_MARK: usize = 4;

/// The whole text of the event that is open.
#[derive(Debug)]
pub struct EventText {
    id: String,
    /// None: it is on its way, or it could not be read
    text: Option<String>,
    /// which question it is, the answer on an older one is dropped
    ask: u64,
    /// the events were loaded again, so this one can be changed
    stale: bool,
}

impl EventText {
    pub(super) fn mark_stale(&mut self) {
        self.stale = true;
    }
}

/// What the panel shows, None for nothing.
fn shown(preview: &str, whole: Option<&str>) -> Option<String> {
    let text = match whole {
        Some(t) => for_view(t),
        None => {
            let start = clean_preview(preview);
            let cut = preview.chars().count() >= PREVIEW_CUT;
            for_view(&if cut { format!("{start}\u{2026}") } else { start })
        }
    };
    (!text.is_empty()).then_some(text)
}

/// Plain text for the view with the links, that one reads markdown: there a single new line
/// is only a space, and the lines were glued together.
fn for_view(text: &str) -> String {
    let text: String = text.chars().take(MAX_SHOWN).collect();
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || (line.len() >= LINE_MARK && line.chars().all(|c| c == '_')) {
            gap = true;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if gap { "\n\n" } else { "  \n" });
        }
        gap = false;
        // "---" under a line makes a title of that line, and # or > in front is a mark too
        let marks = line.starts_with(['#', '>']) || line.chars().all(|c| matches!(c, '-' | '='));
        if marks {
            out.push('\\');
        }
        push_plain(&mut out, &line);
    }
    out
}

/// The text of an invite is from somebody else: "[your bank](https://other)" may not become
/// a link with an other name on it. Only an address that is written out is one.
fn push_plain(out: &mut String, line: &str) {
    for (i, c) in line.char_indices() {
        let written_out = || ["<http://", "<https://", "<mailto:"].iter().any(|s| line[i..].starts_with(s));
        if matches!(c, '\\' | '[' | '*' | '`') || (c == '<' && !written_out()) {
            out.push('\\');
        }
        out.push(c);
    }
}

impl Shell {
    /// The text for the panel of `e`.
    pub(super) fn event_text(&self, e: &Event) -> Option<String> {
        let whole = self.cal.text.as_ref().filter(|t| t.id == e.id).and_then(|t| t.text.as_deref());
        shown(&e.preview, whole)
    }

    /// Ask the whole text of the event on screen, once. Runs with every frame, an event is
    /// opened from many places.
    pub(crate) fn want_event_text(&mut self, cx: &mut Context<Self>) {
        // the next meeting lies over the calendar
        let meeting = self.meeting_panel.as_deref().and_then(|id| self.bell.coming(id));
        let Some(e) = meeting.or_else(|| self.cal.open_event()) else {
            return;
        };
        let known = self.cal.text.as_ref().filter(|t| t.id == e.id);
        if self.demo || known.is_some_and(|t| !t.stale) {
            return;
        }
        // the one of before stays on screen while the new one comes
        let old = known.and_then(|t| t.text.clone());
        let ask = self.cal.text.as_ref().map_or(0, |t| t.ask.wrapping_add(1));
        let entry = |text| Some(EventText { id: e.id.clone(), text, ask, stale: false });
        if crate::caldav::is_dav(&e.calendar_id) {
            let text = self.dav_description(e, true);
            self.cal.text = entry(text);
            return;
        }
        // not signed in yet: asked again later
        let Some(handle) = self.event_handle(&e.calendar_id) else {
            return;
        };
        let id = e.id.clone();
        self.cal.text = entry(old);
        let task = self.rt.spawn(async move { mail::calendar::event_body(&handle, &id).await });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            let _ = this.update(cx, |shell, cx| {
                let Some(t) = shell.cal.text.as_mut().filter(|t| t.ask == ask) else {
                    return;
                };
                match got {
                    Ok(Ok(html)) => t.text = Some(richtext::from_html(&html).flat_text()),
                    // the start of the text is still there
                    Ok(Err(err)) => tracing::warn!("calendar: the text of an event: {err:#}"),
                    Err(err) => tracing::error!("calendar: reading the text of an event crashed: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_stays_a_line() {
        assert_eq!(for_view("one\r\ntwo\n\n\n three   four "), "one  \ntwo\n\nthree four");
        assert_eq!(for_view(" \n\n"), "");
        // the line of a teams invite goes, a name with underscores not
        assert_eq!(for_view("a\n________\nb_c"), "a\n\nb_c");
    }

    #[test]
    fn text_that_looks_like_a_mark_stays_text() {
        assert_eq!(for_view("Title\n---\n# 5"), "Title  \n\\---  \n\\# 5");
        assert_eq!(for_view("- milk\n- bread"), "- milk  \n- bread");
    }

    #[test]
    fn an_invite_can_not_hide_where_a_link_goes() {
        assert_eq!(for_view("[bank](https://x.example)"), "\\[bank](https://x.example)");
        // a backslash of the sender does not undo ours
        assert_eq!(for_view("\\[bank](https://x.example)"), "\\\\\\[bank](https://x.example)");
        assert_eq!(for_view("<a href=x>bank</a> 2*3"), "\\<a href=x>bank\\</a> 2\\*3");
        // the address itself stays a link
        assert_eq!(for_view("see <https://x.example/a_b>"), "see <https://x.example/a_b>");
    }

    #[test]
    fn a_cut_start_says_that_there_is_more() {
        let long = "word ".repeat(51);
        assert!(shown(&long, None).unwrap().ends_with("word\u{2026}"));
        assert_eq!(shown("short", None).as_deref(), Some("short"));
        assert_eq!(shown(&long, Some("all of it")).as_deref(), Some("all of it"));
        assert_eq!(shown("", None), None);
        // the text was made empty in an other program
        assert_eq!(shown("old", Some(" ")), None);
    }

    #[test]
    fn a_text_without_end_is_not_drawn_whole() {
        assert_eq!(for_view(&"a".repeat(MAX_SHOWN * 2)).len(), MAX_SHOWN);
    }
}
