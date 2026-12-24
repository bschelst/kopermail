// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Html mail as styled text. Links are clickable, the address shows in the status bar on
//! hover like a browser does, so a link text can not hide where it goes.

use std::ops::Range;

use gpui::{
    FontStyle, FontWeight, HighlightStyle, InteractiveText, StrikethroughStyle, StyledText,
    UnderlineStyle, WeakEntity, px,
};
use mail::format::RichLine;

use crate::state::Shell;
use crate::theme::Palette;

/// whole text, the style runs, and the link ranges with their address
pub(crate) struct Layout {
    pub text: String,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub links: Vec<(Range<usize>, String)>,
}

pub(crate) fn layout(lines: &[RichLine], p: &Palette) -> Layout {
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            text.push('\n');
        }
        for span in line {
            let start = text.len();
            if span.image {
                text.push_str(&format!("[image: {}]", span.text.trim()));
            } else {
                text.push_str(&span.text);
            }
            let range = start..text.len();
            if range.is_empty() {
                continue;
            }
            let mut style = HighlightStyle::default();
            let mut styled = false;
            if span.bold {
                style.font_weight = Some(FontWeight::BOLD);
                styled = true;
            }
            if span.italic || span.image {
                style.font_style = Some(FontStyle::Italic);
                styled = true;
            }
            if span.image {
                style.color = Some(p.muted);
            }
            if span.strike {
                style.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                });
                styled = true;
            }
            if span.mono {
                style.background_color = Some(p.raised);
                styled = true;
            }
            if let Some(url) = &span.link {
                style.color = Some(p.accent);
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(p.accent),
                    wavy: false,
                });
                styled = true;
                // one link with a bold letter in it is still one link, else the
                // text of only a piece is compared with the address
                match links.last_mut() {
                    Some((last, same)) if *same == *url && last.end == range.start => {
                        last.end = range.end;
                    }
                    _ => links.push((range.clone(), url.clone())),
                }
            }
            if styled {
                highlights.push((range, style));
            }
        }
    }
    Layout {
        text,
        highlights,
        links,
    }
}

pub(crate) fn rich_text(
    lines: &[RichLine],
    p: &Palette,
    find: Option<&str>,
    shell: WeakEntity<Shell>,
) -> InteractiveText {
    let Layout {
        text,
        mut highlights,
        links,
    } = layout(lines, p);
    // the hits of find get a colour on top of their own style
    if let Some(q) = find {
        let mark = HighlightStyle {
            background_color: Some(gpui::hsla(0.15, 1., 0.5, 0.4)),
            ..Default::default()
        };
        let hits = super::find::text_hits(&text, q);
        highlights = super::find::with_marks(highlights, &hits, mark);
    }
    let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
    // what each link says, for the warning when it goes to an other site
    let says: Vec<String> = ranges.iter().map(|r| text.get(r.clone()).unwrap_or_default().to_owned()).collect();
    // click and hover share the one list, no copy of every url
    let urls = std::rc::Rc::new(links);
    let hover_links = urls.clone();
    let click_shell = shell.clone();
    InteractiveText::new(
        "mail-body",
        StyledText::new(text).with_highlights(highlights),
    )
    .on_click(ranges, move |i, _, cx| {
        if let Some((_, url)) = urls.get(i) {
            let _ = click_shell.update(cx, |s, cx| s.open_shown_link(says.get(i).map_or("", String::as_str), url, cx));
        }
    })
    .on_hover(move |at, _, _, cx| {
        let url = at.and_then(|at| {
            hover_links
                .iter()
                .find(|(r, _)| r.contains(&at))
                .map(|(_, u)| u.clone())
        });
        let _ = shell.update(cx, |s, cx| {
            if s.hover_link != url {
                s.hover_link = url;
                cx.notify();
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail::format::Span;

    #[test]
    fn a_link_with_a_bold_letter_stays_one_link() {
        let part = |text: &str, bold: bool, url: &str| Span {
            text: text.into(),
            bold,
            link: Some(url.into()),
            ..Span::default()
        };
        let lines = vec![vec![
            part("paypal.co", false, "https://paypal.com"),
            part("m", true, "https://paypal.com"),
            part("other", false, "https://x.com"),
        ]];
        let l = layout(&lines, &Palette::for_tests());
        assert_eq!(l.links.len(), 2);
        assert_eq!(l.links[0].0, 0..10);
        assert_eq!(l.links[1].0, 10..15);
    }

    #[test]
    fn ranges_line_up_with_the_text() {
        let p = Palette::for_tests();
        let lines = vec![
            vec![
                Span {
                    text: "Hi ".into(),
                    ..Span::default()
                },
                Span {
                    text: "you".into(),
                    bold: true,
                    ..Span::default()
                },
            ],
            vec![Span {
                text: "site".into(),
                link: Some("https://x.com".into()),
                ..Span::default()
            }],
        ];
        let l = layout(&lines, &p);
        assert_eq!(l.text, "Hi you\nsite");
        assert_eq!(&l.text[l.highlights[0].0.clone()], "you");
        assert_eq!(&l.text[l.links[0].0.clone()], "site");
    }
}
