// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The text in the panel of an open event. The list of events has only the start of it,
//! so the whole one is asked when the panel opens. Till it is there the start shows.

use gpui::Context;
use mail::calendar::Event;

use super::clean_preview;
use crate::state::Shell;
use crate::views::plain_select::esc_into;

/// the server cuts the start of the text at 255 characters
const PREVIEW_CUT: usize = 250;
/// more than this is not drawn, Edit has the rest
const MAX_SHOWN: usize = 20_000;
/// a row of this many underscores is a line of a teams invite, no text
const LINE_MARK: usize = 4;
/// the text goes on after this
const MORE: char = '\u{2026}';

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
    /// the last try did not work, a next time the event opens it is asked again
    failed: bool,
    /// its event is on screen
    open: bool,
}

impl EventText {
    pub(super) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// `id` is the event on screen now. A text that failed is not asked again with each frame
    /// while it is open, a server that says no would get hundreds of requests.
    fn seen(&mut self, id: Option<&str>) {
        self.open = id == Some(self.id.as_str());
        self.stale |= self.failed && !self.open;
    }

    /// The answer came. It can be closed meanwhile, and open again before the next frame.
    fn answered(&mut self, ok: bool) {
        self.failed = !ok;
        self.stale |= self.failed && !self.open;
    }
}

/// What the panel shows, None for nothing.
fn shown(preview: &str, whole: Option<&str>) -> Option<String> {
    let html = match whole {
        Some(t) => for_view(t),
        None => {
            let start = clean_preview(preview);
            let cut = preview.chars().count() >= PREVIEW_CUT;
            for_view(&if cut { format!("{start}{MORE}") } else { start })
        }
    };
    (!html.is_empty()).then_some(html)
}

/// The text as html for the view: every line a <div>, everything of the sender escaped, and
/// only a written out address is a link. An invite comes from anybody, as markdown it could
/// make its own layout, and nested quotes without end.
fn for_view(text: &str) -> String {
    let mut chars = text.chars();
    let mut text: String = chars.by_ref().take(MAX_SHOWN).collect();
    if chars.next().is_some() {
        text.push(MORE);
    }
    let mut out = String::with_capacity(text.len() * 2);
    let mut gap = false;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || (line.len() >= LINE_MARK && line.chars().all(|c| c == '_')) {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            // a empty div has no height
            out.push_str("<div>&nbsp;</div>");
        }
        gap = false;
        out.push_str("<div>");
        push_line(&mut out, &line);
        out.push_str("</div>");
    }
    out
}

fn push_line(out: &mut String, line: &str) {
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let Some(word) = address_at(rest) else {
            esc_into(out, c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        // what a click does not open is no link. A cut one goes to the wrong place
        let link = !word.ends_with(MORE) && mail::format::safe_link(word).is_some();
        if link {
            out.push_str("<a href=\"");
            word.chars().for_each(|c| esc_into(out, c));
            out.push_str("\">");
        }
        word.chars().for_each(|c| esc_into(out, c));
        if link {
            out.push_str("</a>");
        }
        rest = &rest[word.len()..];
    }
}

/// The address `text` starts with, without the point or bracket of the sentence around it.
fn address_at(text: &str) -> Option<&str> {
    let start = ["https://", "http://", "mailto:"].into_iter().find(|s| text.starts_with(s))?;
    let end = text.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"')).unwrap_or(text.len());
    let mut word = &text[..end];
    // between < and > it is whole, there nothing is of the sentence
    if !text[end..].starts_with('>') {
        word = word.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
        if word.ends_with(')') && !word.contains('(') {
            word = word.trim_end_matches([')', '.', ',']);
        }
    }
    (word.len() > start.len()).then_some(word)
}

/// The text in the panel, made by `for_view`. It can be selected and its links opened.
pub(super) fn event_text_view(html: String) -> gpui_kit::component::text::TextView {
    gpui_kit::component::text::TextView::html("cal-event-text", html)
        .selectable(true)
        // not a scroll area of its own: inside the scrolling panel a drag scrolled in
        // stead of selecting
        .scrollable(false)
        .on_link_click(|url, _, _, cx| match mail::format::safe_link(url) {
            Some(u) => cx.open_url(&u),
            None => tracing::info!("a link in an event is no web or mail address, not opened"),
        })
}

/// The text of the html with the address after every link, like the server writes it in the
/// start of the text. Without it "Join here" was only two words.
fn with_addresses(html: &str) -> String {
    let doc = richtext::from_html(html);
    let mut out = String::new();
    for b in &doc.blocks {
        // a long address around many lines comes with every one of them
        if out.len() > MAX_SHOWN * 4 {
            break;
        }
        // one link can be more runs, a bold word in it for example
        for part in b.runs.chunk_by(|x, y| x.style.link == y.style.link) {
            let words: String = part.iter().flat_map(|r| r.text.chars()).filter(|c| *c != richtext::IMAGE_CHAR).collect();
            let Some(url) = part[0].style.link.as_deref() else {
                out.push_str(&words);
                continue;
            };
            let shown = words.trim();
            if !shown.is_empty() && shown != url && Some(shown) != url.strip_prefix("mailto:") {
                out.push_str(words.trim_end());
                out.push(' ');
            }
            out.push_str(&format!("<{url}>"));
            // the space at the end was in the link
            if words.ends_with(char::is_whitespace) {
                out.push(' ');
            }
        }
        out.push('\n');
    }
    out
}

impl Shell {
    /// The events are changed: the text is asked again, the old one stays till then.
    pub(crate) fn event_text_changed(&mut self) {
        if let Some(t) = self.cal.text.as_mut() {
            t.mark_stale();
        }
    }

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
        let on_screen = meeting.or_else(|| self.cal.open_event()).cloned();
        if let Some(t) = self.cal.text.as_mut() {
            t.seen(on_screen.as_ref().map(|e| e.id.as_str()));
        }
        let Some(e) = on_screen.as_ref() else { return };
        let known = self.cal.text.as_ref().filter(|t| t.id == e.id);
        if self.demo || known.is_some_and(|t| !t.stale) {
            return;
        }
        // the one of before stays on screen while the new one comes
        let old = known.and_then(|t| t.text.clone());
        let ask = self.cal.text.as_ref().map_or(0, |t| t.ask.wrapping_add(1));
        let entry = |text| Some(EventText { id: e.id.clone(), text, ask, stale: false, failed: false, open: true });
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
        // an other account starts with an empty calendar, there the first ask has the same number
        let account = self.account_gen;
        self.cal.text = entry(old);
        let task = self.rt.spawn(async move { mail::calendar::event_body(&handle, &id).await });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            let _ = this.update(cx, |shell, cx| {
                if shell.account_gen != account {
                    return;
                }
                let Some(t) = shell.cal.text.as_mut().filter(|t| t.ask == ask) else {
                    return;
                };
                t.answered(matches!(got, Ok(Ok(_))));
                match got {
                    Ok(Ok(html)) => t.text = Some(with_addresses(&html)),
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
    fn a_text_that_failed_is_asked_again_when_the_event_opens_again() {
        let new = || EventText { id: "e".into(), text: None, ask: 0, stale: false, failed: false, open: true };
        let mut t = new();
        t.answered(false);
        t.seen(Some("e"));
        assert!(!t.stale, "not while it is open");
        t.seen(None);
        assert!(t.stale);
        // an other event lies over it
        let mut under = new();
        under.answered(false);
        under.seen(Some("other"));
        assert!(under.stale);
        // closed first, then the answer
        let mut late = new();
        late.seen(None);
        assert!(!late.stale);
        late.answered(false);
        assert!(late.stale);
        let mut good = new();
        good.answered(true);
        good.seen(None);
        assert!(!good.stale);
    }

    #[test]
    fn every_line_stays_a_line() {
        assert_eq!(
            for_view("one\r\ntwo\n\n\n three   four "),
            "<div>one</div><div>two</div><div>&nbsp;</div><div>three four</div>"
        );
        assert_eq!(for_view(" \n\n"), "");
        // the line of a teams invite goes, a name with underscores not
        assert_eq!(for_view("a\n________\nb_c"), "<div>a</div><div>&nbsp;</div><div>b_c</div>");
    }

    #[test]
    fn nothing_of_the_sender_makes_layout() {
        for text in ["# 5", "- - - x", "~~~", "$$", "[bank](https://)", "a*b*", "\\"] {
            assert_eq!(for_view(text), format!("<div>{text}</div>"));
        }
        assert_eq!(
            for_view("<a href=\"https://x.example\">bank</a><img src=x>"),
            "<div>&lt;a href=&quot;<a href=\"https://x.example\">https://x.example</a>&quot;&gt;bank&lt;/a&gt;&lt;img src=x&gt;</div>"
        );
        // this many quotes in each other took the app down
        let deep = for_view(&format!("- {}", ">".repeat(MAX_SHOWN)));
        assert_eq!(deep.matches('<').count(), 2);
    }

    /// the addresses that can be clicked
    fn links(text: &str) -> Vec<String> {
        for_view(text).split("<a href=\"").skip(1).map(|p| p.split('"').next().unwrap().replace("&amp;", "&")).collect()
    }

    #[test]
    fn a_link_opens_what_is_written() {
        assert_eq!(links("go https://x.example/a?b[0]=1*2&c=_d_."), ["https://x.example/a?b[0]=1*2&c=_d_"]);
        assert_eq!(links("(see https://x.example/a), or https://y.example/b_(c)"), ["https://x.example/a", "https://y.example/b_(c)"]);
        assert_eq!(links("<mailto:a@b.example> <https://x.example/a.>"), ["mailto:a@b.example", "https://x.example/a."]);
        // a click would not open these
        assert!(links("https:// javascript:x() file:///etc/passwd https://x.example/o'b").is_empty());
    }

    #[test]
    fn a_link_keeps_its_address() {
        let html = r#"<p>Hi, <a href="https://x.example/j?a[0]=1*2">Join <b>here</b> </a>now</p><p><a href="https://y.example/">https://y.example/</a></p><p><a href="mailto:a@b.example">a@b.example</a></p>"#;
        let text = with_addresses(html);
        assert_eq!(
            text,
            "Hi, Join here <https://x.example/j?a[0]=1*2> now\n<https://y.example/>\n<mailto:a@b.example>\n"
        );
        assert_eq!(links(&text).len(), 3);
        // a script is no link, a picture has no text
        assert_eq!(with_addresses(r#"<a href="javascript:x()">go</a>"#), "go\n");
        assert!(!with_addresses(r#"a<img src="cid:logo@x">b"#).contains(richtext::IMAGE_CHAR));
        let many = format!(r#"<a href="https://x.example/{}">{}</a>"#, "a".repeat(1900), "x<br>".repeat(5000));
        assert!(with_addresses(&many).len() < MAX_SHOWN * 5);
    }

    #[test]
    fn a_cut_start_says_that_there_is_more() {
        let long = "word ".repeat(51);
        assert!(shown(&long, None).unwrap().ends_with("word\u{2026}</div>"));
        assert_eq!(shown("short", None).as_deref(), Some("<div>short</div>"));
        assert_eq!(shown(&long, Some("all of it")).as_deref(), Some("<div>all of it</div>"));
        assert_eq!(shown("", None), None);
        // the text was made empty in an other program
        assert_eq!(shown("old", Some(" ")), None);
        // half an address goes to an other page
        let half = format!("{}https://x.example/meet", "a ".repeat(120));
        assert!(!shown(&half, None).unwrap().contains("<a "));
    }

    #[test]
    fn a_text_without_end_is_not_drawn_whole() {
        assert!(for_view(&"a".repeat(MAX_SHOWN * 2)).len() < MAX_SHOWN + 20);
        assert!(links(&format!("https://x.example/{}", "a".repeat(MAX_SHOWN))).is_empty());
    }
}
