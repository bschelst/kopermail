// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Theme: gpui-kit light/dark as the base, our accent and high contrast on top.
//! Views read a small Palette so they stay independent from the kit's color names.

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{App, Hsla, WindowAppearance, hsla};
use settings::{Appearance, Shade};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub selected: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub danger: Hsla,
    pub flag: Hsla,
    /// done, all fine (green in most themes)
    pub success: Hsla,
    /// busy or wait (orange in most themes)
    pub warning: Hsla,
}

impl Palette {
    /// The warning color for text. On a light background the orange of the theme is
    /// to light to read, there it gets darker (same hue). Dark themes keep it.
    pub fn warning_text(&self) -> Hsla {
        if self.bg.l > 0.5 {
            Hsla { l: self.warning.l.min(0.36), a: 1.0, ..self.warning }
        } else {
            self.warning
        }
    }
}

#[cfg(test)]
impl Palette {
    pub fn for_tests() -> Self {
        let c = gpui::hsla(0., 0., 0.5, 1.);
        Self {
            bg: c,
            surface: c,
            raised: c,
            selected: c,
            border: c,
            text: c,
            muted: c,
            accent: c,
            on_accent: c,
            danger: c,
            flag: c,
            success: c,
            warning: c,
        }
    }
}

pub struct Scheme {
    pub id: &'static str,
    pub name: &'static str,
    /// accent in light mode, dark mode gets it a bit lighter
    hue: f32,
    sat: f32,
}

pub const SCHEMES: [Scheme; 10] = [
    Scheme {
        id: "rusty",
        name: "Copper",
        hue: 20.0,
        sat: 0.62,
    },
    Scheme {
        id: "outlook",
        name: "Blue",
        hue: 207.0,
        sat: 0.85,
    },
    Scheme {
        id: "teal",
        name: "Teal",
        hue: 178.0,
        sat: 0.60,
    },
    Scheme {
        id: "forest",
        name: "Forest",
        hue: 140.0,
        sat: 0.45,
    },
    Scheme {
        id: "plum",
        name: "Plum",
        hue: 290.0,
        sat: 0.40,
    },
    Scheme {
        id: "rose",
        name: "Rose",
        hue: 340.0,
        sat: 0.60,
    },
    Scheme {
        id: "indigo",
        name: "Indigo",
        hue: 235.0,
        sat: 0.55,
    },
    Scheme {
        id: "amber",
        name: "Amber",
        hue: 40.0,
        sat: 0.85,
    },
    Scheme {
        id: "slate",
        name: "Slate",
        hue: 215.0,
        sat: 0.18,
    },
    Scheme {
        id: "ocean",
        name: "Ocean",
        hue: 195.0,
        sat: 0.75,
    },
];

impl Scheme {
    /// the accent as the light mode shows it, for the swatch in settings
    pub fn swatch(&self) -> gpui::Hsla {
        hsla(self.hue / 360.0, self.sat, 0.45, 1.0)
    }
}

pub fn scheme(id: &str) -> &'static Scheme {
    SCHEMES.iter().find(|s| s.id == id).unwrap_or(&SCHEMES[0])
}

fn is_dark(shade: Shade, system: WindowAppearance) -> bool {
    match shade {
        Shade::Light => false,
        Shade::Dark | Shade::HighContrast => true,
        Shade::System => {
            matches!(
                system,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ) || desktop_prefers_dark()
        }
    }
}

/// The ui toolkit reports Light on KDE Wayland even with a dark desktop, so also ask the
/// freedesktop settings portal (color-scheme 1 = prefer dark). Asked once, cached.
fn desktop_prefers_dark() -> bool {
    static DARK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DARK.get_or_init(|| {
        if !cfg!(target_os = "linux") {
            return false;
        }
        let out = std::process::Command::new("busctl")
            .args([
                "--user",
                "--timeout=1",
                "call",
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.Settings",
                "ReadOne",
                "ss",
                "org.freedesktop.appearance",
                "color-scheme",
            ])
            .output();
        match out {
            Ok(o) if o.status.success() => parse_portal_answer(&String::from_utf8_lossy(&o.stdout)),
            _ => false,
        }
    })
}

/// busctl prints `v u 1`, the last number is the scheme.
fn parse_portal_answer(text: &str) -> bool {
    text.split_whitespace().last() == Some("1")
}

/// Push the settings into the kit theme, so kit widgets (inputs, menus, buttons) match.
pub fn apply(appearance: &Appearance, system: WindowAppearance, cx: &mut App) {
    let dark = is_dark(appearance.shade, system);
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let s = scheme(&appearance.scheme);
    let accent = hsla(s.hue / 360.0, s.sat, if dark { 0.62 } else { 0.45 }, 1.0);
    let high_contrast = appearance.shade == Shade::HighContrast;
    Theme::update(cx, |t| {
        let on_accent = if dark {
            hsla(0.0, 0.0, 0.08, 1.0)
        } else {
            hsla(0.0, 0.0, 1.0, 1.0)
        };
        let hover = hsla(s.hue / 360.0, s.sat, if dark { 0.68 } else { 0.40 }, 1.0);
        t.primary = accent;
        t.primary_hover = hover;
        t.primary_active = hover;
        t.primary_foreground = on_accent;
        t.button_primary = accent;
        t.button_primary_hover = hover;
        t.button_primary_active = hover;
        t.button_primary_foreground = on_accent;
        // a red button is solid red with white text, like outlook. The theme default was
        // a dark red with red text, it looked like a button that is turned off
        let red = hsla(0.0, 0.70, if dark { 0.50 } else { 0.45 }, 1.0);
        let red_hover = hsla(0.0, 0.70, if dark { 0.56 } else { 0.40 }, 1.0);
        t.button_danger = red;
        t.button_danger_hover = red_hover;
        t.button_danger_active = red_hover;
        t.button_danger_foreground = hsla(0.0, 0.0, 1.0, 1.0);
        t.ring = accent;
        if dark {
            // menus and dropdowns a step lighter than the page, like outlook. They had
            // the page black and only a border you could hardly see
            t.popover = hsla(0.0, 0.0, 0.14, 1.0);
        }
        if high_contrast {
            // black and white, the accent is the scheme colour at full strength and light
            // enough to read on black (a grey scheme like slate stays a clear blue grey)
            let strong = hsla(s.hue / 360.0, s.sat.clamp(0.35, 1.0) * 0.5 + 0.5, 0.62, 1.0);
            let black = hsla(0.0, 0.0, 0.0, 1.0);
            t.background = black;
            t.sidebar = black;
            t.popover = black;
            t.foreground = hsla(0.0, 0.0, 1.0, 1.0);
            t.muted_foreground = hsla(0.0, 0.0, 0.85, 1.0);
            t.border = hsla(0.0, 0.0, 1.0, 1.0);
            t.primary = strong;
            t.primary_hover = strong;
            t.primary_active = strong;
            t.primary_foreground = black;
            t.button_primary = strong;
            t.button_primary_hover = strong;
            t.button_primary_active = strong;
            t.button_primary_foreground = black;
            t.ring = strong;
        }
    });
}

pub fn palette(cx: &App) -> Palette {
    let t = cx.theme();
    Palette {
        bg: t.background,
        surface: t.sidebar,
        raised: t.list_hover,
        // a tint of the accent, so selection and accent read as one color
        selected: t.primary.opacity(0.16),
        border: t.border,
        text: t.foreground,
        muted: t.muted_foreground,
        accent: t.primary,
        on_accent: t.primary_foreground,
        danger: t.danger,
        flag: hsla(0.0, 0.75, 0.55, 1.0),
        success: t.success,
        warning: t.warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_answer() {
        assert!(parse_portal_answer("v u 1\n"));
        assert!(!parse_portal_answer("v u 0"));
        assert!(!parse_portal_answer(""));
    }

    #[test]
    fn warning_text_is_darker_only_on_light() {
        let orange = hsla(0.08, 0.9, 0.55, 1.0);
        let light = Palette { bg: hsla(0.0, 0.0, 1.0, 1.0), warning: orange, ..Palette::for_tests() };
        assert!(light.warning_text().l <= 0.36);
        assert_eq!(light.warning_text().h, orange.h);
        let dark = Palette { bg: hsla(0.0, 0.0, 0.1, 1.0), ..light };
        assert_eq!(dark.warning_text(), orange);
    }

    #[test]
    fn explicit_shades_ignore_the_desktop() {
        assert!(!is_dark(Shade::Light, WindowAppearance::Dark));
        assert!(is_dark(Shade::HighContrast, WindowAppearance::Light));
    }
}
