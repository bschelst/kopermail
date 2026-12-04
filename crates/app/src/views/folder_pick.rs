// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which folder row shows as picked. A folder can be in the pane twice (Favorites and
//! the tree of its account), like outlook only the row that was clicked is lit. When
//! something else picks the folder (start, search exit, keys, move-to jump) the tree.

use gpui::{Styled, prelude::FluentBuilder};

use crate::theme::Palette;

/// Where the row sits in the folder pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowPlace {
    Favorite,
    Tree,
}

/// The row of `row_id` at `place` is the lit one.
pub(crate) fn row_selected(
    selected: Option<&str>,
    from_favorite: bool,
    searching: bool,
    row_id: &str,
    place: RowPlace,
) -> bool {
    let here = if from_favorite {
        RowPlace::Favorite
    } else {
        RowPlace::Tree
    };
    !searching && selected == Some(row_id) && here == place
}

/// The one look of a picked row, for favorites and the tree alike: the accent bar on
/// the left and the fill. Not picked: a clear bar, so the text does not move.
pub(crate) fn row_look<E: Styled + FluentBuilder>(e: E, selected: bool, p: &Palette) -> E {
    e.border_l_2()
        .border_color(if selected {
            p.accent
        } else {
            gpui::transparent_black()
        })
        .when(selected, |d| d.bg(p.selected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_favorite_click_lights_only_the_favorite() {
        let sel = Some("inbox");
        assert!(row_selected(sel, true, false, "inbox", RowPlace::Favorite));
        assert!(!row_selected(sel, true, false, "inbox", RowPlace::Tree));
    }

    #[test]
    fn a_tree_click_lights_only_the_tree_row() {
        let sel = Some("inbox");
        assert!(row_selected(sel, false, false, "inbox", RowPlace::Tree));
        assert!(!row_selected(sel, false, false, "inbox", RowPlace::Favorite));
    }

    #[test]
    fn other_rows_and_search_light_nothing() {
        assert!(!row_selected(Some("inbox"), false, false, "sent", RowPlace::Tree));
        assert!(!row_selected(Some("inbox"), true, false, "sent", RowPlace::Favorite));
        assert!(!row_selected(Some("inbox"), false, true, "inbox", RowPlace::Tree));
        assert!(!row_selected(None, false, false, "inbox", RowPlace::Tree));
    }
}
