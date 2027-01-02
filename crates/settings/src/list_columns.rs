// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The column view of the message list, like the classic table of outlook desktop:
//! which columns show, how wide they are, and if the day groups stay.

use lang::tr;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Compact: the two line list. Columns: the table with a header row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum ListLayout {
    #[default]
    Compact,
    Columns,
}

impl ListLayout {
    pub const ALL: [ListLayout; 2] = [Self::Compact, Self::Columns];

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => tr!("Compact"),
            Self::Columns => tr!("Columns"),
        }
    }
}

// a word we dont know (hand edit, newer version) is the compact list, not a broken file
impl From<String> for ListLayout {
    fn from(s: String) -> Self {
        if s.eq_ignore_ascii_case("columns") {
            Self::Columns
        } else {
            Self::Compact
        }
    }
}

impl From<ListLayout> for String {
    fn from(l: ListLayout) -> Self {
        // not the label: that one is in the language of the screen
        match l {
            ListLayout::Compact => "compact",
            ListLayout::Columns => "columns",
        }
        .to_owned()
    }
}

/// One column of the table. The order of ALL is the order on screen, like outlook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListColumn {
    Importance,
    Kind,
    Attachment,
    From,
    Subject,
    Received,
    Size,
    Categories,
    Flag,
}

impl ListColumn {
    pub const ALL: [ListColumn; 9] = [
        Self::Importance,
        Self::Kind,
        Self::Attachment,
        Self::From,
        Self::Subject,
        Self::Received,
        Self::Size,
        Self::Categories,
        Self::Flag,
    ];

    /// the name in the settings file
    pub fn key(self) -> &'static str {
        match self {
            Self::Importance => "importance",
            Self::Kind => "kind",
            Self::Attachment => "attachment",
            Self::From => "from",
            Self::Subject => "subject",
            Self::Received => "received",
            Self::Size => "size",
            Self::Categories => "categories",
            Self::Flag => "flag",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    /// the name in the Field Chooser
    pub fn label(self) -> &'static str {
        match self {
            Self::Importance => tr!("Importance"),
            Self::Kind => tr!("Icon"),
            Self::Attachment => tr!("Attachment"),
            Self::From => tr!("From"),
            Self::Subject => tr!("Subject"),
            Self::Received => tr!("Received"),
            Self::Size => tr!("Size"),
            Self::Categories => tr!("Categories"),
            Self::Flag => tr!("Flag Status"),
        }
    }

    /// the small icon columns have a fixed width, subject fills up
    pub fn resizable(self) -> bool {
        // subject takes the rest of the row
        matches!(
            self,
            Self::From | Self::Received | Self::Size | Self::Categories
        )
    }

    pub fn default_width(self) -> f32 {
        match self {
            Self::Importance | Self::Kind | Self::Attachment | Self::Flag => 22.,
            Self::From => 180.,
            Self::Subject => 300.,
            // a chinese or japanese date is longer, else the time falls off
            Self::Received if matches!(lang::current(), "zh-CN" | "ja") => 210.,
            Self::Received => 165.,
            Self::Size => 70.,
            Self::Categories => 110.,
        }
    }

    /// (min, max) of a width, the icon columns cannot change
    pub fn width_range(self) -> (f32, f32) {
        match self {
            Self::From => (60., 500.),
            Self::Subject => (80., 1200.),
            Self::Received => (60., 260.),
            Self::Size => (40., 160.),
            Self::Categories => (50., 400.),
            c => (c.default_width(), c.default_width()),
        }
    }

    pub fn clamp_width(self, w: f32) -> f32 {
        let (lo, hi) = self.width_range();
        if w.is_finite() {
            w.clamp(lo, hi)
        } else {
            self.default_width()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListColumns {
    pub layout: ListLayout,
    /// keys of the columns that show
    pub shown: Vec<String>,
    /// the screen order the user dragged the headers in, by key; empty (or a column
    /// not in it) is the order of outlook
    pub order: Vec<String>,
    /// widths the user dragged, by key; a missing one is the default width
    pub widths: BTreeMap<String, f32>,
    /// the day groups (Today, Yesterday...) as header rows
    pub in_groups: bool,
}

impl Default for ListColumns {
    fn default() -> Self {
        Self {
            layout: ListLayout::Compact,
            shown: ListColumn::ALL.iter().map(|c| c.key().to_owned()).collect(),
            widths: BTreeMap::new(),
            in_groups: true,
            order: Vec::new(),
        }
    }
}

impl ListColumns {
    /// All columns in screen order: the dragged order first, the rest in outlook order.
    fn ranked(&self) -> Vec<ListColumn> {
        let mut out: Vec<ListColumn> = Vec::new();
        for c in self.order.iter().filter_map(|k| ListColumn::from_key(k)) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        for c in ListColumn::ALL {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    /// The columns that show, in screen order. Subject is always there.
    pub fn visible(&self) -> Vec<ListColumn> {
        self.ranked()
            .into_iter()
            .filter(|c| *c == ListColumn::Subject || self.shown.iter().any(|k| k == c.key()))
            .collect()
    }

    /// A copy with `c` moved to just before `before` (None: to the end), like dragging
    /// a header in outlook. The same column or a unknown spot changes nothing.
    pub fn with_moved(&self, c: ListColumn, before: Option<ListColumn>) -> Self {
        if before == Some(c) {
            return self.clone();
        }
        let mut order: Vec<ListColumn> = self.ranked().into_iter().filter(|x| *x != c).collect();
        let at = before
            .and_then(|b| order.iter().position(|x| *x == b))
            .unwrap_or(order.len());
        order.insert(at, c);
        Self {
            order: order.into_iter().map(|x| x.key().to_owned()).collect(),
            ..self.clone()
        }
    }

    pub fn is_shown(&self, c: ListColumn) -> bool {
        self.visible().contains(&c)
    }

    pub fn width(&self, c: ListColumn) -> f32 {
        self.widths
            .get(c.key())
            .map_or_else(|| c.default_width(), |w| c.clamp_width(*w))
    }

    /// A copy with the column shown or hidden. Subject cant go.
    pub fn with_shown(&self, c: ListColumn, on: bool) -> Self {
        let mut shown: Vec<String> = self
            .visible()
            .into_iter()
            .filter(|x| *x != c)
            .map(|x| x.key().to_owned())
            .collect();
        if on || c == ListColumn::Subject {
            shown.push(c.key().to_owned());
        }
        Self {
            shown,
            ..self.clone()
        }
        .sanitized()
    }

    /// A copy with one width set (clamped). Icon columns keep theirs.
    pub fn with_width(&self, c: ListColumn, w: f32) -> Self {
        let mut widths = self.widths.clone();
        if c.resizable() {
            widths.insert(c.key().to_owned(), c.clamp_width(w));
        }
        Self {
            widths,
            ..self.clone()
        }
    }

    /// Unknown keys out, once each in outlook order, widths clamped.
    pub fn sanitized(self) -> Self {
        let order = self
            .ranked()
            .into_iter()
            .map(|c| c.key().to_owned())
            .collect::<Vec<_>>();
        // nothing dragged yet: keep it empty, then a new column of a later version
        // lands on its outlook place
        let order = if self.order.is_empty() {
            Vec::new()
        } else {
            order
        };
        let shown = ListColumn::ALL
            .into_iter()
            .filter(|c| *c == ListColumn::Subject || self.shown.iter().any(|k| k == c.key()))
            .map(|c| c.key().to_owned())
            .collect();
        let widths = self
            .widths
            .into_iter()
            .filter_map(|(k, w)| {
                let c = ListColumn::from_key(&k).filter(|c| c.resizable())?;
                Some((k, c.clamp_width(w)))
            })
            .collect();
        Self {
            shown,
            widths,
            order,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_drops_unknown_and_clamps() {
        let mut widths = BTreeMap::new();
        widths.insert("from".to_owned(), 5_000.);
        widths.insert("size".to_owned(), 1.);
        widths.insert("flag".to_owned(), 300.);
        widths.insert("bogus".to_owned(), 100.);
        let c = ListColumns {
            layout: ListLayout::Columns,
            shown: vec!["size".into(), "bogus".into(), "from".into(), "from".into()],
            widths,
            in_groups: false,
            order: vec!["bogus".into()],
        }
        .sanitized();
        // outlook order, once each, subject always there
        assert_eq!(c.shown, ["from", "subject", "size"]);
        assert_eq!(c.widths.get("from"), Some(&500.));
        assert_eq!(c.widths.get("size"), Some(&40.));
        assert!(!c.widths.contains_key("flag"), "icon columns have no width");
        assert!(!c.widths.contains_key("bogus"));
        assert_eq!(c.width(ListColumn::Flag), 22.);
    }

    #[test]
    fn subject_cannot_be_hidden() {
        let c = ListColumns::default().with_shown(ListColumn::Subject, false);
        assert!(c.is_shown(ListColumn::Subject));
        let c = c.with_shown(ListColumn::Size, false);
        assert!(!c.is_shown(ListColumn::Size));
        assert!(
            c.with_shown(ListColumn::Size, true)
                .is_shown(ListColumn::Size)
        );
    }

    #[test]
    fn drag_moves_a_column() {
        let c = ListColumns::default();
        let first = c.visible()[0];
        let last = *c.visible().last().unwrap_or(&first);
        let moved = c.with_moved(last, Some(first));
        assert_eq!(moved.visible()[0], last);
        assert_eq!(moved.visible().len(), c.visible().len());
        // to the end, and the same spot is no change
        let back = moved.with_moved(last, None);
        assert_eq!(back.visible(), c.visible());
        assert_eq!(c.with_moved(first, Some(first)), c);
        // the order survives a save and a sanitize
        let json = serde_json::to_string(&moved).unwrap_or_default();
        let read: ListColumns = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(read.sanitized().visible(), moved.visible());
        // a old file without order is the outlook order
        let old: ListColumns = serde_json::from_str(r#"{"layout":"columns"}"#).unwrap_or_default();
        assert_eq!(old.visible(), c.visible());
    }

    #[test]
    fn width_is_clamped() {
        let c = ListColumns::default().with_width(ListColumn::From, f32::NAN);
        assert_eq!(c.width(ListColumn::From), 180.);
        let c = c.with_width(ListColumn::Received, 10.);
        assert_eq!(c.width(ListColumn::Received), 60.);
    }

    #[test]
    fn layout_reads_unknown_words() {
        let c: ListColumns = serde_json::from_str(r#"{"layout":"tiles"}"#).unwrap_or_default();
        assert_eq!(c.layout, ListLayout::Compact);
        let c: ListColumns = serde_json::from_str(r#"{"layout":"columns"}"#).unwrap_or_default();
        assert_eq!(c.layout, ListLayout::Columns);
        assert_eq!(
            serde_json::to_string(&ListLayout::Columns).unwrap_or_default(),
            r#""columns""#
        );
    }
}
