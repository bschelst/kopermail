// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Notifications and the look of the window.

use lang::tr;
use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub enabled: bool,
    pub sound: bool,
    /// which sound, a name of the freedesktop sound theme (one of SOUND_CHOICES)
    pub sound_name: String,
    /// show subject and sender in the notification, off for shared screens
    pub show_preview: bool,
    /// a small card in the window itself too, at the top right
    pub in_app: bool,
    /// a popup with Accept / Tentative / Decline when a meeting invite comes in by mail
    pub invite_popups: bool,
    /// a reminder card (and desktop notification) before a meeting starts
    pub meeting_reminders: bool,
    /// minutes before the start, one of REMIND_BEFORE_CHOICES
    pub remind_before_mins: u32,
    /// how many times a reminder nobody answered comes back, one of REMIND_REPEAT_CHOICES
    pub remind_repeat: u32,
    /// minutes between those, one of REMIND_EVERY_CHOICES
    pub remind_every_mins: u32,
    /// seconds a popup of new mail or a new invite stays, 0: until it is closed. One of
    /// POPUP_SECS_CHOICES. Meeting reminders stay until answered, they have their own.
    pub popup_secs: u32,
    /// the unread count on the icon in the task bar or dock
    pub badge: bool,
}

/// the lead times you can pick for a meeting reminder, in minutes
pub const REMIND_BEFORE_CHOICES: [u32; 6] = [0, 1, 5, 10, 15, 30];
/// how often an unanswered reminder may come again
pub const REMIND_REPEAT_CHOICES: [u32; 5] = [0, 1, 2, 3, 5];
/// minutes between two of those
pub const REMIND_EVERY_CHOICES: [u32; 3] = [1, 2, 5];
/// how long a popup stays, in seconds; 0 is until it is closed
pub const POPUP_SECS_CHOICES: [u32; 6] = [5, 10, 15, 30, 60, 0];

/// the sounds to pick from: (sound theme name, label). Short ones, the desktop plays
/// them from its own sound theme
pub const SOUND_CHOICES: [(&str, &str); 5] = [
    ("message-new-email", "Mail"),
    ("message", "Message"),
    ("bell", "Bell"),
    ("dialog-information", "Chime"),
    ("complete", "Done"),
];

/// The sound name for the notification of this OS. The choices are freedesktop names,
/// windows knows only its own few (else the toast is silent) and macOS takes the
/// names of /System/Library/Sounds.
pub fn sound_for_os(name: &str) -> &str {
    if cfg!(windows) {
        match name {
            "message-new-email" => "Mail",
            "message" => "IM",
            "bell" => "Reminder",
            "complete" => "SMS",
            _ => "Default",
        }
    } else if cfg!(target_os = "macos") {
        match name {
            "message-new-email" => "Glass",
            "message" => "Ping",
            "bell" => "Hero",
            "complete" => "Tink",
            _ => "Pop",
        }
    } else {
        name
    }
}

/// The choice closest to v, the lower one on a tie. Hand edited files land on a real option.
pub fn nearest_choice(v: u32, choices: &[u32]) -> u32 {
    choices
        .iter()
        .copied()
        .min_by_key(|c| (c.abs_diff(v), *c))
        .unwrap_or(v)
}

impl Notifications {
    /// the reminder numbers snapped to what the settings page offers
    pub fn sanitized(self) -> Self {
        Self {
            remind_before_mins: nearest_choice(self.remind_before_mins, &REMIND_BEFORE_CHOICES),
            remind_repeat: nearest_choice(self.remind_repeat, &REMIND_REPEAT_CHOICES),
            remind_every_mins: nearest_choice(self.remind_every_mins, &REMIND_EVERY_CHOICES),
            // 0 (stay) is kept as it is, nearest would turn it in 5 s
            popup_secs: if self.popup_secs == 0 {
                0
            } else {
                nearest_choice(self.popup_secs, &POPUP_SECS_CHOICES[..5])
            },
            // an unknown name (an old or hand edited file) is the mail sound
            sound_name: if SOUND_CHOICES.iter().any(|(n, _)| *n == self.sound_name) {
                self.sound_name
            } else {
                SOUND_CHOICES[0].0.to_owned()
            },
            ..self
        }
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: false,
            sound_name: SOUND_CHOICES[0].0.to_owned(),
            show_preview: true,
            in_app: true,
            invite_popups: true,
            meeting_reminders: true,
            // 15 minutes was the fixed time before there was a setting
            remind_before_mins: 15,
            remind_repeat: 0,
            remind_every_mins: 2,
            popup_secs: 10,
            badge: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shade {
    #[default]
    System,
    Light,
    Dark,
    HighContrast,
}

impl Shade {
    pub const ALL: [Shade; 4] = [Self::System, Self::Light, Self::Dark, Self::HighContrast];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => tr!("System"),
            Self::Light => tr!("Light"),
            Self::Dark => tr!("Dark"),
            Self::HighContrast => tr!("High contrast"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub shade: Shade,
    /// id of a color scheme, unknown ids fall back to the default in the ui
    pub scheme: String,
    /// a theme file of the user (id = file name in the themes folder), it goes over
    /// the shade and the scheme. None or a file that is gone: the normal look
    pub theme: Option<String>,
    pub font_size: f32,
    pub compact: bool,
    /// a picture behind the top bar, like the themes of outlook on the web
    pub header_image: Option<std::path::PathBuf>,
    /// the big ribbon (large buttons, group names), false: one line of buttons
    pub ribbon_big: bool,
    /// the folder pane at the left of the mail, the hamburger and View hide it
    pub folder_pane: bool,
    /// a name of your own at the top left instead of Kopermail, None: Kopermail
    pub title: Option<String>,
    /// the title bar of the desktop instead of our own top bar as title bar, the
    /// fallback for a desktop where the own one does not work well
    pub system_title_bar: bool,
    /// a thin edge in the theme colour around the pane that has the keys
    pub focus_edge: bool,
    pub emoji: crate::EmojiLook,
}

/// the most characters a title of your own can have
pub const MAX_TITLE: usize = 30;

/// A title as it may show: one line, no control characters, at most MAX_TITLE.
pub fn clean_title(t: &str) -> Option<String> {
    let t: String = t
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE)
        .collect();
    let t = t.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            shade: Shade::System,
            scheme: "rusty".into(),
            theme: None,
            font_size: 14.0,
            compact: false,
            header_image: None,
            ribbon_big: true,
            folder_pane: true,
            title: None,
            system_title_bar: false,
            focus_edge: false,
            emoji: crate::EmojiLook::default(),
        }
    }
}
