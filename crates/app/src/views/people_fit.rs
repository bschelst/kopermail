// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The To and Cc lines of an opened mail, like outlook: each line as wide as the
//! header, as many names as fit (measured with the real font), "+N more" for the rest.
//! Used by the reading pane and the mail window.

use std::cell::RefCell;
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_kit::component::{h_flex, v_flex};

use crate::theme::Palette;

/// between two names
pub(crate) const SEP: &str = "; ";
/// the gap before "+N more"
const MORE_GAP: f32 = 4.;
/// the open list scrolls past this height
const MAX_OPEN_H: f32 = 160.;
/// the expand chevron right after the first line
const CHEVRON_W: f32 = 24.;
/// a little room left over, the sum of the names is a measure, not the paint
const SLACK: f32 = 6.;
/// room a cut last name needs to be worth showing (a few letters and the "...")
const MIN_PART: f32 = 56.;
/// the teams dot before a name and its gap
const DOT: f32 = 8.;
const DOT_W: f32 = DOT + 4.;

/// The teams dot before a name or address on a header line (To, Cc, From).
pub(crate) fn small_dot(rgb: u32) -> gpui::Div {
    div()
        .flex_none()
        .size(px(DOT))
        .mr(px(DOT_W - DOT))
        .rounded_full()
        .bg(gpui::rgb(rgb))
}

/// One To or Cc line: the label and the names to show (display name, else the address).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PeopleLine {
    pub label: &'static str,
    pub names: Vec<String>,
    /// the address of each name, for the contact card
    pub addrs: Vec<String>,
    /// the colour of the teams dot of each name, None: no dot
    pub dots: Vec<Option<u32>>,
}

impl PeopleLine {
    pub(crate) fn new(label: &'static str, list: &[String]) -> Option<Self> {
        let (names, addrs): (Vec<String>, Vec<String>) = list
            .iter()
            .filter(|r| !r.trim().is_empty())
            .map(|r| {
                let (name, addr) = super::reader::split_name(r);
                (if name.is_empty() { addr.clone() } else { name }, addr)
            })
            .unzip();
        let dots = vec![None; names.len()];
        (!names.is_empty()).then_some(Self { label, names, addrs, dots })
    }

    /// The teams dots of the names, from `dot` by address.
    pub(crate) fn with_dots(mut self, dot: impl Fn(&str) -> Option<u32>) -> Self {
        self.dots = self.addrs.iter().map(|a| dot(a)).collect();
        self
    }

    /// the room the dots of the first `shown` names take
    fn dots_w(&self, shown: usize) -> f32 {
        self.dots.iter().take(shown).filter(|d| d.is_some()).count() as f32 * DOT_W
    }

    pub(crate) fn text(&self, shown: usize) -> String {
        let n = shown.clamp(1, self.names.len());
        format!("{}: {}", self.label, self.names[..n].join(SEP))
    }

    fn more(rest: usize) -> String {
        format!("+{rest} more")
    }
}

/// How many names of a line fit in `avail` px. `measure` gives the width of a text.
/// At least one: a first name too long for the line is cut with "...", the "+N more"
/// stays in view next to it.
pub(crate) fn fit_count(line: &PeopleLine, avail: f32, measure: &dyn Fn(&str) -> f32) -> usize {
    let n = line.names.len();
    if n <= 1 {
        return n;
    }
    let avail = avail - SLACK;
    let sep = measure(SEP);
    let mut used = measure(&format!("{}: ", line.label));
    let tail_of = |rest: usize| {
        if rest > 0 {
            MORE_GAP + measure(&PeopleLine::more(rest))
        } else {
            0.
        }
    };
    let mut best = 1;
    for (k, name) in line.names.iter().enumerate() {
        let before = used + if k > 0 { sep } else { 0. };
        let dot = if line.dots.get(k).copied().flatten().is_some() { DOT_W } else { 0. };
        used = before + dot + measure(name);
        let shown = k + 1;
        if used + tail_of(n - shown) <= avail {
            best = shown;
            continue;
        }
        // does not fit whole: show its start cut with "..." when there is real room
        // left, else the line ends in a gap while more names wait
        if k > 0 && avail - before - tail_of(n - shown) >= MIN_PART {
            best = shown;
        }
        break;
    }
    best
}

/// What the lines measured last time: the width, the lines, and the counts that fit.
#[derive(Default)]
pub(crate) struct FitState {
    width: f32,
    key: u64,
    counts: Vec<usize>,
    /// every name of every line shows whole: no chevron needed
    all_shown: bool,
}

pub(crate) type FitCell = Rc<RefCell<FitState>>;

fn key_of(lines: &[PeopleLine]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.hash(&mut h);
    h.finish()
}

/// The counts to draw with now: what the last measure found for these lines, else one
/// name each (the first frame, the next one has the real numbers).
fn counts_now(cell: &FitCell, lines: &[PeopleLine]) -> Vec<usize> {
    let st = cell.borrow();
    if st.key == key_of(lines) && st.counts.len() == lines.len() {
        st.counts.clone()
    } else {
        vec![1; lines.len()]
    }
}

/// Measures the line box each paint; other names or another width: count again with
/// the font of the box, and draw again when a count changed.
fn measure<V: 'static>(
    cell: FitCell,
    lines: Vec<PeopleLine>,
    cx: &mut Context<V>,
) -> impl gpui::IntoElement {
    let this = cx.entity().downgrade();
    gpui::canvas(
        move |b, window: &mut Window, cx| {
            let w = f32::from(b.size.width);
            let key = key_of(&lines);
            {
                let st = cell.borrow();
                if (st.width - w).abs() <= 0.5 && st.key == key {
                    return;
                }
            }
            let style = window.text_style();
            let font = style.font();
            let size = style.font_size.to_pixels(window.rem_size());
            let ts = window.text_system().clone();
            let width_of = |t: &str| {
                let run = gpui::TextRun {
                    len: t.len(),
                    font: font.clone(),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                f32::from(ts.shape_line(SharedString::from(t.to_owned()), size, &[run], None).width)
            };
            // the first line shares its row with the chevron
            let counts: Vec<usize> = lines
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    let room = if i == 0 { w - CHEVRON_W } else { w };
                    fit_count(l, room, &width_of)
                })
                .collect();
            let all_shown = lines.iter().zip(&counts).enumerate().all(|(i, (l, n))| {
                let room = if i == 0 { w - CHEVRON_W } else { w };
                *n >= l.names.len() && width_of(&l.text(*n)) + l.dots_w(*n) <= room - SLACK
            });
            let changed = {
                let mut st = cell.borrow_mut();
                let changed = st.counts != counts || st.key != key || st.all_shown != all_shown;
                *st = FitState { width: w, key, counts, all_shown };
                changed
            };
            if changed {
                let this = this.clone();
                cx.defer(move |cx| {
                    let _ = this.update(cx, |_, cx| cx.notify());
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// The lines, collapsed (fitted, with "+N more") or open (all, in a box that scrolls
/// past MAX_OPEN_H). `open_all` runs on a click on "+N more". The caller sets text size
/// and colour around it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn people_lines<V: 'static>(
    id: &'static str,
    lines: &[PeopleLine],
    open: bool,
    cell: &FitCell,
    p: &Palette,
    chevron: AnyElement,
    open_all: fn(&mut V, &mut Context<V>),
    hover: &Hover,
    cx: &mut Context<V>,
) -> AnyElement {
    if open {
        let mut col = v_flex().min_w_0();
        for (i, l) in lines.iter().enumerate() {
            col = col.child(names_row(id, i, l, l.names.len(), true, hover, cx));
        }
        let all = div()
            .id((id, 0usize))
            .flex_1()
            .min_w_0()
            .max_h(px(MAX_OPEN_H))
            .overflow_y_scroll()
            .child(col);
        return h_flex()
            .items_start()
            .gap_1()
            .child(all)
            .child(div().flex_none().child(chevron))
            .into_any_element();
    }
    let counts = counts_now(cell, lines);
    // nothing hidden: no chevron that only flips without showing more
    let all_shown = {
        let st = cell.borrow();
        st.all_shown && st.key == key_of(lines)
    };
    let mut chevron = (!all_shown).then_some(chevron);
    let mut rows = v_flex().min_w_0();
    for (i, (l, shown)) in lines.iter().zip(counts).enumerate() {
            let rest = l.names.len().saturating_sub(shown.max(1));
            let first_extra = if i == 0 { chevron.take() } else { None };
            rows = rows.child(
                h_flex()
                    .min_w_0()
                    .gap(px(MORE_GAP))
                    .child(names_row(id, i, l, shown, false, hover, cx))
                    .when(rest > 0, |row| {
                        row.child(
                            div()
                                .id((id, 100 + i))
                                .flex_none()
                                .cursor_pointer()
                                .text_color(p.accent)
                                .child(PeopleLine::more(rest))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    open_all(v, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .children(first_extra.map(|c| div().flex_none().child(c))),
            );
    }
    div()
        .relative()
        .w_full()
        .min_w_0()
        .child(rows)
        .child(measure(cell.clone(), lines.to_vec(), cx))
        .into_any_element()
}

/// where the contact card of the names opens: its place and the mail
pub(crate) struct Hover {
    pub place: SharedString,
    pub mail: String,
}

/// "To:" and the first `shown` names, each its own element that opens the contact
/// card on hover. Collapsed the last name is cut with "...", open the names wrap.
fn names_row<V: 'static>(
    id: &'static str,
    line: usize,
    l: &PeopleLine,
    shown: usize,
    wrap: bool,
    hover: &Hover,
    cx: &mut Context<V>,
) -> AnyElement {
    let n = shown.clamp(1, l.names.len());
    let mut row = h_flex()
        .min_w_0()
        .when(wrap, |d| d.flex_wrap())
        .child(div().flex_none().pr_1().child(format!("{}:", l.label)));
    for k in 0..n {
        let last = k + 1 == n;
        let name = l.names[k].clone();
        let addr = l.addrs.get(k).cloned().unwrap_or_default();
        // the teams dot, like outlook, outside the name so the underline skips it
        let dot = l.dots.get(k).copied().flatten().map(small_dot);
        let el = div()
            .id(SharedString::from(format!("{id}-{line}-{k}")))
            .cursor_pointer()
            .hover(|s| s.underline())
            .map(|d| if last && !wrap { d.min_w_0().truncate() } else { d.flex_none() })
            .child(SharedString::from(if last { name.clone() } else { format!("{name}{SEP}") }));
        let named = crate::hover_card::hover_name(
            el,
            hover.place.clone(),
            name,
            addr,
            hover.mail.clone(),
            false,
            cx,
        );
        row = match dot {
            // open, the names wrap: dot and name as one piece, never apart on two lines
            Some(dot) if wrap => row.child(h_flex().flex_none().items_center().child(dot).child(named)),
            Some(dot) => row.child(dot).child(named),
            None => row.child(named),
        };
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 7 px a letter, close enough for the rule
    fn w(t: &str) -> f32 {
        7. * t.chars().count() as f32
    }

    fn line(n: usize) -> PeopleLine {
        PeopleLine {
            label: "To",
            names: (0..n).map(|i| format!("Person {i:02}")).collect(),
            addrs: Vec::new(),
            dots: Vec::new(),
        }
    }

    #[test]
    fn names_from_display_name_or_address() {
        let l = PeopleLine::new(
            "Cc",
            &["Ann Lee <ann@example.com>".into(), " ".into(), "bob@example.com".into()],
        )
        .unwrap();
        assert_eq!(l.names, vec!["Ann Lee".to_string(), "bob@example.com".to_string()]);
        assert_eq!(l.text(2), "Cc: Ann Lee; bob@example.com");
        assert_eq!(l.addrs, vec!["ann@example.com".to_string(), "bob@example.com".to_string()]);
        assert!(PeopleLine::new("To", &[" ".into()]).is_none());
    }

    #[test]
    fn fills_the_width_and_keeps_room_for_more() {
        let l = line(100);
        let one = fit_count(&l, 200., &w);
        let many = fit_count(&l, 900., &w);
        assert!(one >= 1);
        assert!(many > one, "{many} > {one}");
        // the start of the last shown name (whole or cut) and the more label fit
        let last = many - 1;
        let start = w("To: ")
            + (0..last).map(|i| w(&l.names[i])).sum::<f32>()
            + w(SEP) * last as f32;
        assert!(start + MIN_PART + MORE_GAP + w(&PeopleLine::more(100 - many)) <= 900.);
        // the next name would not even get its start in
        let next = start + w(&l.names[last]) + w(SEP);
        assert!(next + MIN_PART + MORE_GAP + w(&PeopleLine::more(100 - many - 1)) > 900. - SLACK);
    }

    #[test]
    fn a_long_second_name_is_cut_not_left_out() {
        // the Cc line of round 4: a short name, then one far too long for the rest
        let l = PeopleLine {
            label: "Cc",
            names: vec!["Pieter-Jan Oosterhuis".into(), "X".repeat(120), "Ann Lee".into()],
            addrs: Vec::new(),
            dots: Vec::new(),
        };
        assert_eq!(fit_count(&l, 600., &w), 2);
        // too narrow for a useful start: the first one alone
        assert_eq!(fit_count(&l, 260., &w), 1);
    }

    #[test]
    fn the_dots_take_room() {
        let plain = line(100);
        let dotted = PeopleLine { dots: vec![Some(0x6BB700); 100], ..line(100) };
        // with a dot before every name fewer names fit on the same width
        assert!(fit_count(&dotted, 900., &w) < fit_count(&plain, 900., &w));
        assert_eq!(dotted.dots_w(3), 3. * DOT_W);
        assert_eq!(plain.dots_w(3), 0.);
    }

    #[test]
    fn all_fit_without_a_more_label() {
        let l = line(3);
        assert_eq!(fit_count(&l, 2000., &w), 3);
    }

    #[test]
    fn a_too_long_first_name_still_shows_alone() {
        let l = line(5);
        assert_eq!(fit_count(&l, 30., &w), 1);
        assert_eq!(fit_count(&line(1), 10., &w), 1);
        assert_eq!(fit_count(&line(0), 10., &w), 0);
    }

    #[test]
    fn a_wider_pane_never_shows_fewer() {
        let l = line(40);
        let mut last = 0;
        for width in (100..2000).step_by(50) {
            let n = fit_count(&l, width as f32, &w);
            assert!(n >= last);
            last = n;
        }
    }
}
