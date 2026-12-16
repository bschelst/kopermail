// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn defaults_are_nine_to_five_on_weekdays() {
    let g = General::default();
    assert_eq!((g.work_start, g.work_end), (540, 1020));
    assert!(g.is_work_day(0) && g.is_work_day(4));
    assert!(!g.is_work_day(5) && !g.is_work_day(6));
}

#[test]
fn broken_hours_and_days_are_cleaned() {
    let raw =
        r#"{"general": {"work_start": 1000, "work_end": 600, "work_days": [6, 9, 2, 2]}}"#;
    let s = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
    assert_eq!((s.general.work_start, s.general.work_end), (540, 1020));
    assert_eq!(s.general.work_days, vec![2, 6]);
    assert_eq!(clean_work_hours(480, 5000), (480, DAY_MINUTES));
    assert_eq!(clean_work_hours(2000, 3000), (540, 1020));
}

#[test]
fn invite_popups_are_on_in_an_old_file() {
    let raw = r#"{"notifications": {"enabled": false, "in_app": true}}"#;
    let s = serde_json::from_str::<Settings>(raw).unwrap();
    assert!(s.notifications.invite_popups);
    let off = r#"{"notifications": {"invite_popups": false}}"#;
    let s = serde_json::from_str::<Settings>(off).unwrap();
    assert!(!s.notifications.invite_popups);
}

#[test]
fn reminder_settings_default_and_snap() {
    let s = serde_json::from_str::<Settings>(r#"{"notifications": {}}"#).unwrap();
    assert!(s.notifications.meeting_reminders);
    assert_eq!(s.notifications.remind_before_mins, 15);
    assert_eq!(s.notifications.popup_secs, 10);
    assert_eq!(s.notifications.remind_repeat, 0);
    let raw = r#"{"notifications": {"remind_before_mins": 9999, "remind_repeat": 4,
            "remind_every_mins": 0}}"#;
    let s = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
    assert_eq!(s.notifications.remind_before_mins, 30);
    assert_eq!(
        s.notifications.remind_repeat, 3,
        "a tie goes to the lower one"
    );
    assert_eq!(s.notifications.remind_every_mins, 1);
    assert_eq!(nearest_choice(7, &REMIND_BEFORE_CHOICES), 5);
    assert_eq!(nearest_choice(5, &[]), 5);
}

#[test]
fn an_old_file_gets_the_default_hours() {
    let s = serde_json::from_str::<Settings>(r#"{"general": {}}"#).unwrap();
    assert_eq!(s.general.work_days, vec![0, 1, 2, 3, 4]);
    assert_eq!(s.general.work_end, DEFAULT_WORK_END);
}
