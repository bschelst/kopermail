// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Where the timed events of one day column go, like outlook: side by side when they
//! overlap, a "+N" block when there is no room for more, and the long ones (a whole
//! working day) as a thin strip on the left so they dont eat a column.
//! Pure, minutes and pixels in, places out, no ui here.

/// an event narrower than this gets no column of its own, it goes in the "+N"
/// (72 px is about ten letters of the title, under that it was only "Cu…")
pub const MIN_BLOCK: f32 = 72.;
/// from this long (minutes) an event is a strip on the left
pub const LONG_MIN: f32 = 8. * 60.;
/// room of one strip lane: 6 px strip and a gap
pub const STRIP_W: f32 = 8.;
/// more long events at the same time than this, the rest are normal blocks again
pub const MAX_STRIPS: usize = 3;

/// One timed event of the day: `id` is free (the index of the event), times in
/// minutes after midnight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub id: usize,
    pub start: f32,
    pub end: f32,
}

/// A placed event: column `col` of `cols` in its overlap group (for a strip: its lane).
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub id: usize,
    pub start: f32,
    pub end: f32,
    pub col: usize,
    pub cols: usize,
}

/// The "+N" block: the events of `hidden` had no room, it sits in column `col`.
#[derive(Debug, Clone, PartialEq)]
pub struct More {
    pub start: f32,
    pub end: f32,
    pub col: usize,
    pub cols: usize,
    pub hidden: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DayLayout {
    pub blocks: Vec<Block>,
    pub strips: Vec<Block>,
    pub more: Vec<More>,
}

impl DayLayout {
    /// lanes of strips on the left, the blocks start right of them
    pub fn lanes(&self) -> usize {
        self.strips.iter().map(|s| s.col + 1).max().unwrap_or(0)
    }
}

/// Lay out one day column of `width` px. `min_block` is the narrowest block, `long`
/// the length (minutes) from where an event becomes a strip (0 = never).
pub fn lay_out(spans: &[Span], width: f32, min_block: f32, long: f32) -> DayLayout {
    let (longs, mut rest): (Vec<Span>, Vec<Span>) = spans
        .iter()
        .copied()
        .partition(|s| long > 0. && s.end - s.start >= long);
    // long ones get lanes the same way, too many at once go back to the normal ones
    let mut strips = Vec::new();
    for group in clusters(&longs) {
        for (s, lane) in group {
            if lane < MAX_STRIPS {
                strips.push(block(s, lane, 1));
            } else {
                rest.push(s);
            }
        }
    }
    let mut out = DayLayout {
        strips,
        ..DayLayout::default()
    };
    let room = (width - out.lanes() as f32 * STRIP_W).max(0.);
    let max_cols = if min_block > 0. && room.is_finite() {
        ((room / min_block).floor() as usize).max(1)
    } else {
        usize::MAX
    };
    for group in clusters(&rest) {
        place_cluster(group, max_cols, &mut out);
    }
    out
}

fn block(s: Span, col: usize, cols: usize) -> Block {
    Block {
        id: s.id,
        start: s.start,
        end: s.end,
        col,
        cols,
    }
}

/// by start, the longer one first, then the id so it is the same every time
fn sorted(spans: &[Span]) -> Vec<Span> {
    let mut v = spans.to_vec();
    v.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then((b.end - b.start).total_cmp(&(a.end - a.start)))
            .then(a.id.cmp(&b.id))
    });
    v
}

/// Groups of events that overlap each other (also through others, a chain), each
/// event with its column: the first one free at its start (greedy interval partition).
fn clusters(spans: &[Span]) -> Vec<Vec<(Span, usize)>> {
    let mut out = Vec::new();
    let mut cur: Vec<(Span, usize)> = Vec::new();
    let mut col_ends: Vec<f32> = Vec::new();
    let mut group_end = f32::MIN;
    for s in sorted(spans) {
        if !cur.is_empty() && s.start >= group_end {
            out.push(std::mem::take(&mut cur));
            col_ends.clear();
        }
        let col = match col_ends.iter().position(|e| *e <= s.start) {
            Some(c) => c,
            None => {
                col_ends.push(f32::MIN);
                col_ends.len() - 1
            }
        };
        if let Some(end) = col_ends.get_mut(col) {
            *end = s.end;
        }
        group_end = if cur.is_empty() {
            s.end
        } else {
            group_end.max(s.end)
        };
        cur.push((s, col));
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// One overlap group: all columns when they fit, else the first ones and a "+N"
/// column for the rest.
fn place_cluster(group: Vec<(Span, usize)>, max_cols: usize, out: &mut DayLayout) {
    let cols = group.iter().map(|(_, c)| c + 1).max().unwrap_or(1);
    if cols <= max_cols {
        out.blocks
            .extend(group.into_iter().map(|(s, c)| block(s, c, cols)));
        return;
    }
    // one column stays free for the "+N"; at least one real column, also when tight
    let shown = max_cols.saturating_sub(1).max(1);
    let total = shown + 1;
    let mut hidden = Vec::new();
    for (s, c) in group {
        if c < shown {
            out.blocks.push(block(s, c, total));
        } else {
            hidden.push(s);
        }
    }
    // the hidden ones that touch each other share one "+N"
    let mut run: Option<More> = None;
    for s in sorted(&hidden) {
        match run.as_mut() {
            Some(m) if s.start < m.end => {
                m.end = m.end.max(s.end);
                m.hidden.push(s.id);
            }
            _ => {
                out.more.extend(run.take());
                run = Some(More {
                    start: s.start,
                    end: s.end,
                    col: shown,
                    cols: total,
                    hidden: vec![s.id],
                });
            }
        }
    }
    out.more.extend(run);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(id: usize, start_h: f32, end_h: f32) -> Span {
        Span {
            id,
            start: start_h * 60.,
            end: end_h * 60.,
        }
    }

    fn cols_of(l: &DayLayout, id: usize) -> (usize, usize) {
        let b = l.blocks.iter().find(|b| b.id == id).expect("placed");
        (b.col, b.cols)
    }

    #[test]
    fn no_overlap_is_full_width() {
        let l = lay_out(&[sp(0, 9., 10.), sp(1, 10., 11.), sp(2, 13., 14.)], 300., 50., LONG_MIN);
        assert_eq!(l.blocks.len(), 3);
        assert!(l.blocks.iter().all(|b| (b.col, b.cols) == (0, 1)));
        assert!(l.more.is_empty() && l.strips.is_empty());
    }

    #[test]
    fn two_overlapping_share() {
        let l = lay_out(&[sp(0, 9., 10.), sp(1, 9.5, 10.5)], 300., 50., LONG_MIN);
        assert_eq!(cols_of(&l, 0), (0, 2));
        assert_eq!(cols_of(&l, 1), (1, 2));
    }

    #[test]
    fn the_longer_one_goes_first() {
        let l = lay_out(&[sp(0, 9., 9.5), sp(1, 9., 11.)], 300., 50., LONG_MIN);
        assert_eq!(cols_of(&l, 1), (0, 2));
        assert_eq!(cols_of(&l, 0), (1, 2));
    }

    #[test]
    fn a_chain_is_one_group_and_reuses_columns() {
        // a overlaps b, b overlaps c, a and c not: two columns for all three
        let list = [sp(0, 9., 10.), sp(1, 9.5, 10.5), sp(2, 10.25, 11.), sp(3, 12., 13.)];
        let l = lay_out(&list, 300., 50., LONG_MIN);
        assert_eq!(cols_of(&l, 0), (0, 2));
        assert_eq!(cols_of(&l, 1), (1, 2));
        assert_eq!(cols_of(&l, 2), (0, 2));
        // the one after the chain is alone again
        assert_eq!(cols_of(&l, 3), (0, 1));
    }

    #[test]
    fn twenty_at_once_get_a_plus_n() {
        let list: Vec<Span> = (0..20).map(|i| sp(i, 9., 10. + i as f32 * 0.1)).collect();
        // 300 px at 50 px: room for 6, so 5 events and the "+N"
        let l = lay_out(&list, 300., 50., LONG_MIN);
        assert_eq!(l.blocks.len(), 5);
        assert!(l.blocks.iter().all(|b| b.cols == 6 && b.col < 5));
        assert_eq!(l.more.len(), 1);
        let m = &l.more[0];
        assert_eq!((m.col, m.cols, m.hidden.len()), (5, 6, 15));
        // nothing lost, nothing twice
        let mut all: Vec<usize> = l.blocks.iter().map(|b| b.id).chain(m.hidden.clone()).collect();
        all.sort_unstable();
        assert_eq!(all, (0..20).collect::<Vec<_>>());
        // wide enough: no "+N"
        let wide = lay_out(&list, 2000., 50., LONG_MIN);
        assert!(wide.more.is_empty() && wide.blocks.len() == 20);
    }

    #[test]
    fn very_narrow_still_shows_one() {
        let list = [sp(0, 9., 10.), sp(1, 9., 10.), sp(2, 9., 10.)];
        let l = lay_out(&list, 30., 50., LONG_MIN);
        assert_eq!(l.blocks.len(), 1);
        assert_eq!(l.more[0].hidden.len(), 2);
        assert_eq!(l.more[0].cols, 2);
    }

    #[test]
    fn hidden_ones_far_apart_get_their_own_plus_n() {
        // one long meeting in column 0 keeps the group together, the rest is split
        let list = [
            sp(0, 8., 15.),
            sp(1, 9., 10.),
            sp(2, 9., 10.),
            sp(3, 13., 14.),
            sp(4, 13., 14.),
        ];
        let l = lay_out(&list, 100., 50., LONG_MIN);
        assert_eq!(l.blocks.len(), 1);
        assert_eq!(l.more.len(), 2);
        assert_eq!(l.more[0].hidden, vec![1, 2]);
        assert_eq!(l.more[1].hidden, vec![3, 4]);
    }

    #[test]
    fn long_events_become_strips() {
        let list = [sp(0, 9., 18.), sp(1, 10., 11.), sp(2, 8., 16.)];
        let l = lay_out(&list, 300., 50., LONG_MIN);
        assert_eq!(l.strips.len(), 2);
        assert_eq!(l.lanes(), 2);
        // the short one has the whole width for itself
        assert_eq!(l.blocks.len(), 1);
        assert_eq!(cols_of(&l, 1), (0, 1));
        // no long limit: all normal
        let off = lay_out(&list, 300., 50., 0.);
        assert!(off.strips.is_empty() && off.blocks.len() == 3);
    }

    #[test]
    fn too_many_long_ones_go_back_to_blocks() {
        let list: Vec<Span> = (0..5).map(|i| sp(i, 8., 18.)).collect();
        let l = lay_out(&list, 400., 50., LONG_MIN);
        assert_eq!(l.strips.len(), MAX_STRIPS);
        assert_eq!(l.blocks.len(), 5 - MAX_STRIPS);
    }
}
