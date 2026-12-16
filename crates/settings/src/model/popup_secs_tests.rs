// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn popup_time_snaps_to_a_choice_and_zero_stays() {
    let n = |secs| Notifications { popup_secs: secs, ..Notifications::default() }.sanitized();
    assert_eq!(n(0).popup_secs, 0);
    assert_eq!(n(12).popup_secs, 10);
    assert_eq!(n(9999).popup_secs, 60);
    assert_eq!(n(1).popup_secs, 5);
}
