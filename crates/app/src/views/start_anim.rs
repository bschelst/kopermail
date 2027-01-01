// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A little snail that brings your mail while the browser login session starts, with a
//! silly line under it. Only on screen while the session starts, at 8 frames a second.

use lang::tk;
use gpui::{Animation, AnimationExt as _, IntoElement, ParentElement as _, Styled as _, div};
use gpui_kit::component::v_flex;

use crate::theme::Palette;

/// how far the snail crawls, in characters
const TRACK: usize = 24;
/// one crawl over the track
const CRAWL_SECS: u64 = 6;
/// the funny lines, they go round once in a run
const CAPTIONS: [&str; 20] = [
    tk!("Waking up the browser"),
    tk!("Asking Microsoft nicely"),
    tk!("The snail is doing its best"),
    tk!("Sharpening the pencils"),
    tk!("Polishing the inbox"),
    tk!("The snail says hi"),
    tk!("Untangling the internet cables"),
    tk!("Feeding the snail a lettuce leaf"),
    tk!("Tying the snail's shoelaces"),
    tk!("Looking for the reply-all button to hide it"),
    tk!("Sorting out the spam from the ham"),
    tk!("Making a coffee for the snail"),
    tk!("Lining up the envelopes"),
    tk!("Licking the stamps"),
    tk!("Folding the newsletters"),
    tk!("Putting your meetings in a nice order"),
    tk!("Checking if Monday is over yet"),
    tk!("Warming up the paperclips"),
    tk!("Dusting off the attachments"),
    tk!("Shooing away the phishers"),
];
/// crawls in one run of the animation, a new line every 3 seconds
const CRAWLS: u64 = 10;

/// The two lines of the snail at `t` (0..1 of one crawl): the envelope on its back and
/// the snail on the track, the inbox waits at the end.
pub(crate) fn snail_frame(t: f32) -> (String, String) {
    let pos = ((t.clamp(0., 0.9999) * (TRACK + 1) as f32) as usize).min(TRACK);
    let back = format!("{}[=]{}", " ".repeat(pos), " ".repeat(TRACK - pos + 11));
    let ground = format!("{}_@_'-'{}[inbox]", ".".repeat(pos), ".".repeat(TRACK - pos + 1));
    (back, ground)
}

/// The caption at `t` (0..1 of the whole run).
pub(crate) fn caption(t: f32) -> &'static str {
    let ix = (t.clamp(0., 0.9999) * CAPTIONS.len() as f32) as usize;
    lang::text(CAPTIONS[ix.min(CAPTIONS.len() - 1)])
}

/// The snail, the track and the caption, they move on their own.
/// `mono` is a fixed width font that is installed, gpui knows no "monospace" alias
pub(crate) fn crawling_snail(p: &Palette, mono: &'static str) -> impl IntoElement {
    let (muted, accent) = (p.muted, p.accent);
    v_flex()
        .items_center()
        .gap_2()
        .pt_4()
        .with_animation(
            "start-snail",
            Animation::new(std::time::Duration::from_secs(CRAWL_SECS * CRAWLS))
                .repeat()
                .with_max_fps(8.),
            move |el, t| {
                let (back, ground) = snail_frame((t * CRAWLS as f32).fract());
                el.child(
                    v_flex()
                        .font_family(mono)
                        .text_sm()
                        .text_color(accent)
                        .child(div().child(back))
                        .child(div().child(ground)),
                )
                .child(div().text_xs().text_color(muted).child(caption(t)))
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snail_starts_left_and_ends_at_the_inbox() {
        let (_, start) = snail_frame(0.);
        assert!(start.starts_with("_@_'-'"));
        let (_, end) = snail_frame(1.);
        assert!(end.starts_with(&".".repeat(TRACK)));
        assert!(end.ends_with("_@_'-'.[inbox]"));
    }

    #[test]
    fn every_frame_has_the_same_width_so_nothing_jumps() {
        let widths: Vec<(usize, usize)> = (0..=40)
            .map(|i| snail_frame(i as f32 / 40.))
            .map(|(a, b)| (a.chars().count(), b.chars().count()))
            .collect();
        assert!(widths.windows(2).all(|w| w[0] == w[1]), "{widths:?}");
        assert_eq!(widths[0].0, widths[0].1);
    }

    #[test]
    fn the_envelope_rides_on_the_shell() {
        for i in 0..=10 {
            let (back, ground) = snail_frame(i as f32 / 10.);
            assert_eq!(back.find('='), ground.find('@'), "frame {i}");
        }
    }

    #[test]
    fn captions_go_round_and_never_panic() {
        assert_eq!(caption(0.), CAPTIONS[0]);
        assert_eq!(caption(1.), CAPTIONS[CAPTIONS.len() - 1]);
        assert_eq!(caption(-3.), CAPTIONS[0]);
        assert_eq!(caption(f32::NAN), CAPTIONS[0]);
    }
}
