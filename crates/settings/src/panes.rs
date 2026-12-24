// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The widths (and a few heights) of the panes the user dragged, so they come back
//! after a restart. None: the default size of that pane.

use serde::{Deserialize, Serialize};

/// A pane with a size the user can drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    /// the folders at the left of the mail
    Folders,
    /// the mail list with the reading pane at the right
    ListRight,
    /// the mail list with the reading pane under it (a height)
    ListBottom,
    /// the AI panel at the right side
    AiSide,
    /// the small month and the calendars at the left of the calendar
    CalSide,
    /// the panel of a chosen event at the right of the calendar
    CalEvent,
    /// the mails of the conversation under the open mail (a height, the most it takes)
    Thread,
}

impl Pane {
    pub const ALL: [Pane; 7] = [
        Self::Folders,
        Self::ListRight,
        Self::ListBottom,
        Self::AiSide,
        Self::CalSide,
        Self::CalEvent,
        Self::Thread,
    ];

    /// default, smallest and biggest size in px
    pub fn range(self) -> (f32, f32, f32) {
        match self {
            // 150 cut "Sent Items" and "Deleted Items" at 1024 px already
            Self::Folders => (230., 185., 420.),
            Self::ListRight => (430., 280., 1000.),
            Self::ListBottom => (320., 150., 900.),
            Self::AiSide => (340., 260., 640.),
            // the small month needs 240
            Self::CalSide => (240., 240., 420.),
            Self::CalEvent => (340., 280., 640.),
            // some three mails, it was 190 and took too much from the mail itself
            Self::Thread => (140., 60., 600.),
        }
    }

    pub fn default_size(self) -> f32 {
        self.range().0
    }

    /// a size kept in its range, a broken value (nan, inf) is the default
    pub fn clamp(self, v: f32) -> f32 {
        let (d, lo, hi) = self.range();
        if v.is_finite() { v.clamp(lo, hi) } else { d }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PaneSizes {
    pub folders: Option<f32>,
    pub list_right: Option<f32>,
    pub list_bottom: Option<f32>,
    pub ai_side: Option<f32>,
    pub cal_side: Option<f32>,
    pub cal_event: Option<f32>,
    pub thread: Option<f32>,
}

impl PaneSizes {
    fn slot(&self, pane: Pane) -> Option<f32> {
        match pane {
            Pane::Folders => self.folders,
            Pane::ListRight => self.list_right,
            Pane::ListBottom => self.list_bottom,
            Pane::AiSide => self.ai_side,
            Pane::CalSide => self.cal_side,
            Pane::CalEvent => self.cal_event,
            Pane::Thread => self.thread,
        }
    }

    /// the size to use for a pane: the saved one in its range, else the default
    pub fn get(&self, pane: Pane) -> f32 {
        self.slot(pane)
            .map(|v| pane.clamp(v))
            .unwrap_or_else(|| pane.default_size())
    }

    /// a copy with a new size for one pane, kept in range
    pub fn with(self, pane: Pane, v: f32) -> Self {
        let v = Some(pane.clamp(v));
        match pane {
            Pane::Folders => Self { folders: v, ..self },
            Pane::ListRight => Self { list_right: v, ..self },
            Pane::ListBottom => Self { list_bottom: v, ..self },
            Pane::AiSide => Self { ai_side: v, ..self },
            Pane::CalSide => Self { cal_side: v, ..self },
            Pane::CalEvent => Self { cal_event: v, ..self },
            Pane::Thread => Self { thread: v, ..self },
        }
    }

    /// every saved size in range, a hand edited file cant hide a pane
    pub fn sanitized(self) -> Self {
        Pane::ALL.iter().fold(Self::default(), |acc, &p| match self.slot(p) {
            Some(v) => acc.with(p, v),
            None => acc,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_is_the_default() {
        let s = PaneSizes::default();
        assert_eq!(s.get(Pane::Folders), 230.);
        assert_eq!(s.get(Pane::ListBottom), 320.);
    }

    #[test]
    fn bad_values_are_clamped() {
        let s = PaneSizes {
            folders: Some(2.),
            list_right: Some(99_999.),
            ai_side: Some(f32::NAN),
            ..PaneSizes::default()
        }
        .sanitized();
        assert_eq!(s.get(Pane::Folders), 185.);
        assert_eq!(s.get(Pane::ListRight), 1000.);
        assert_eq!(s.get(Pane::AiSide), 340.);
        assert_eq!(s.cal_side, None);
    }

    #[test]
    fn with_keeps_the_others() {
        let s = PaneSizes::default()
            .with(Pane::CalEvent, 400.)
            .with(Pane::Folders, 300.);
        assert_eq!(s.get(Pane::CalEvent), 400.);
        assert_eq!(s.get(Pane::Folders), 300.);
        assert_eq!(s.list_right, None);
    }

    #[test]
    fn the_conversation_height_is_kept() {
        assert_eq!(PaneSizes::default().get(Pane::Thread), 140.);
        let s = PaneSizes::default().with(Pane::Thread, 260.);
        let text = serde_json::to_string(&s).unwrap();
        let back: PaneSizes = serde_json::from_str(&text).unwrap();
        assert_eq!(back.sanitized().get(Pane::Thread), 260.);
        // never away and never the hole window
        assert_eq!(s.with(Pane::Thread, 0.).get(Pane::Thread), 60.);
        assert_eq!(s.with(Pane::Thread, 5000.).get(Pane::Thread), 600.);
    }

    #[test]
    fn old_file_without_panes_reads() {
        let s: PaneSizes = serde_json::from_str("{}").unwrap_or_default();
        assert_eq!(s, PaneSizes::default());
        let s: PaneSizes = serde_json::from_str(r#"{"folders": 260}"#).unwrap_or_default();
        assert_eq!(s.get(Pane::Folders), 260.);
    }
}
