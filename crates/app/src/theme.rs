// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Theme: gpui-kit light/dark as the base, our accent and high contrast on top.
//! Views read a small Palette so they stay independent from the kit's color names.

use lang::tk;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{App, Hsla, WindowAppearance, hsla};
use settings::{Appearance, Shade, ThemeArea, UserTheme};

/// The theme file in use (Settings > Appearance), set by apply, read by palette and
/// backdrop. The pictures are the checked png files the app made of them itself.
#[derive(Default)]
struct UserThemeNow {
    /// the id this was loaded for: the next apply with the same id reads no disk
    id: Option<String>,
    theme: Option<UserTheme>,
    images: [Option<std::sync::Arc<gpui::Image>>; 6],
}

/// a picture the app made of a theme picture is never bigger, else it is not ours
const MAX_THEME_PNG: u64 = 12 * 1024 * 1024;
/// the app makes theme pictures at most 1600 wide or high, a bigger one was put there by hand
const MAX_THEME_SIDE: u32 = 1600;

impl gpui::Global for UserThemeNow {}

/// The text size the fixed sizes in the code are made for.
const NORMAL_TEXT: f32 = 14.;

/// How much bigger the text is then normal, as f32 bits. Set by `apply`, 0 is "not yet".
static TEXT_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 1 at the normal text size, 1.7 at size 24. Never under 1: with small text the panes
/// and columns keep their width.
pub fn text_scale() -> f32 {
    f32::from_bits(TEXT_SCALE.load(std::sync::atomic::Ordering::Relaxed)).max(1.)
}

/// The same, but it does go under 1: for the place of something next to a line of text.
pub fn line_scale() -> f32 {
    f32::from_bits(TEXT_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

/// A fixed size that has text in it, it grows with the text size of the settings.
pub fn spx(v: f32) -> gpui::Pixels {
    gpui::px(v * text_scale())
}

/// The own colours of one part of the window, from a theme file. None: as the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AreaPal {
    pub bg: Option<Hsla>,
    pub card: Option<Hsla>,
    pub text: Option<Hsla>,
    pub muted: Option<Hsla>,
    pub selected: Option<Hsla>,
}

fn hex(c: u32) -> Hsla {
    gpui::rgb(c).into()
}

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
    /// per part of the window, in the order of ThemeArea::ALL
    pub areas: [AreaPal; 6],
}

impl Palette {
    /// The palette inside one part of the window (folder pane, list, reader...). A pane
    /// takes this at its root, so all in it follows the theme without more work.
    pub fn area(&self, a: ThemeArea) -> Palette {
        let i = ThemeArea::ALL.iter().position(|x| *x == a).unwrap_or(0);
        let c = self.areas[i];
        if c == AreaPal::default() {
            return *self;
        }
        let bg = c.bg.unwrap_or(self.bg);
        let text = c.text.unwrap_or(self.text);
        Palette {
            bg,
            surface: c.card.or(c.bg).unwrap_or(self.surface),
            // hover: a little of the text over the own background, light and dark alike.
            // mixed to a solid colour, popups (adress suggestions) use it as there background
            // and with a see thru one the text under the popup came true
            raised: if c.bg.is_some() || c.text.is_some() {
                solid_over(bg, text.opacity(0.08))
            } else {
                self.raised
            },
            selected: c.selected.unwrap_or(self.selected),
            text,
            muted: c.muted.unwrap_or(self.muted),
            ..*self
        }
    }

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
            areas: [AreaPal::default(); 6],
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
        name: tk!("Copper"),
        hue: 20.0,
        sat: 0.62,
    },
    Scheme {
        id: "outlook",
        name: tk!("Blue"),
        hue: 207.0,
        sat: 0.85,
    },
    Scheme {
        id: "teal",
        name: tk!("Teal"),
        hue: 178.0,
        sat: 0.60,
    },
    Scheme {
        id: "forest",
        name: tk!("Forest"),
        hue: 140.0,
        sat: 0.45,
    },
    Scheme {
        id: "plum",
        name: tk!("Plum"),
        hue: 290.0,
        sat: 0.40,
    },
    Scheme {
        id: "rose",
        name: tk!("Rose"),
        hue: 340.0,
        sat: 0.60,
    },
    Scheme {
        id: "indigo",
        name: tk!("Indigo"),
        hue: 235.0,
        sat: 0.55,
    },
    Scheme {
        id: "amber",
        name: tk!("Amber"),
        hue: 40.0,
        sat: 0.85,
    },
    Scheme {
        id: "slate",
        name: tk!("Slate"),
        hue: 215.0,
        sat: 0.18,
    },
    Scheme {
        id: "ocean",
        name: tk!("Ocean"),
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

/// Start the portal question on a thread, at the first paint it is answered then
/// and the ui thread does not wait on busctl.
pub(crate) fn warm_up_desktop_dark() {
    let _ = std::thread::Builder::new().name("desktop-dark".into()).spawn(desktop_prefers_dark);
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

/// The theme file the settings point at, None when there is none or it is not good
/// (then the normal look, and the log says why).
fn chosen_theme(appearance: &Appearance) -> Option<(UserTheme, std::path::PathBuf)> {
    let id = appearance.theme.as_deref()?;
    let dir = settings::themes_dir().ok()?;
    match settings::load_theme(&dir, id) {
        Ok(t) => Some((t, dir)),
        Err(e) => {
            tracing::warn!("theme {id} not used: {e}");
            None
        }
    }
}

/// A png the app made of a theme picture: a plain file, small, and png by its bytes.
pub(crate) fn theme_png(path: &std::path::Path) -> Option<std::sync::Arc<gpui::Image>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_THEME_PNG {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if mail::attachments::image_type(&bytes) != Some("image/png") {
        return None;
    }
    // a small file can say it is 60000 x 60000 and eat all memory when it is drawn: the
    // size in the header (IHDR, right after the signature) is checked before
    let (w, h) = png_size(&bytes)?;
    if w == 0 || h == 0 || w > MAX_THEME_SIDE || h > MAX_THEME_SIDE {
        tracing::warn!("theme picture {} is {w}x{h}, not used", path.display());
        return None;
    }
    Some(std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)))
}

/// Width and height out of the png header, None when it is not a normal IHDR.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let n = |r: std::ops::Range<usize>| bytes.get(r).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes);
    Some((n(16..20)?, n(20..24)?))
}

/// The next apply reads the theme file again (it is new, or a new version of it).
pub(crate) fn forget_user_theme(cx: &mut App) {
    cx.set_global(UserThemeNow::default());
}

/// The colours of a theme file over the kit theme.
fn apply_user_colors(t: &UserTheme, cx: &mut App) {
    let c = &t.colors;
    let accent = hex(c.accent);
    let on_accent = hex(c.on_accent);
    Theme::update(cx, |k| {
        k.background = hex(c.background);
        k.sidebar = hex(c.surface);
        k.popover = hex(c.surface);
        k.foreground = hex(c.text);
        k.popover_foreground = hex(c.text);
        k.sidebar_foreground = hex(c.text);
        k.sidebar_border = hex(c.border);
        k.muted_foreground = hex(c.muted);
        k.border = hex(c.border);
        k.list_hover = hex(c.text).opacity(0.08);
        k.primary = accent;
        k.primary_hover = accent.opacity(0.9);
        k.primary_active = accent.opacity(0.9);
        k.primary_foreground = on_accent;
        k.button_primary = accent;
        k.button_primary_hover = accent.opacity(0.9);
        k.button_primary_active = accent.opacity(0.9);
        k.button_primary_foreground = on_accent;
        k.ring = accent;
    });
}

/// Push the settings into the kit theme, so kit widgets (inputs, menus, buttons) match.
pub fn apply(appearance: &Appearance, system: WindowAppearance, cx: &mut App) {
    // apply comes often (every settings change): the same theme as last time is not read
    // from disk again, the file and the pictures are kept in the global
    let kept = cx
        .try_global::<UserThemeNow>()
        .filter(|n| n.id.is_some() && n.id == appearance.theme && n.theme.is_some())
        .map(|n| (n.theme.clone(), n.images.clone()));
    let user: Option<UserTheme> = match &kept {
        Some((t, _)) => t.clone(),
        None => chosen_theme(appearance).map(|(t, _)| t),
    };
    // a theme file says itself if it is light or dark, it goes over the shade
    let dark = user.as_ref().map_or_else(|| is_dark(appearance.shade, system), |t| t.dark);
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
    let high_contrast = user.is_none() && appearance.shade == Shade::HighContrast;
    let scale = appearance.font_size / NORMAL_TEXT;
    TEXT_SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
    Theme::update(cx, |t| {
        // the rem of every window: the small text, the titles and the padding go along
        // with the text size, before only the plain text did
        t.font_size = gpui::px(16. * scale);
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
        } else {
            // the grey of the theme was to light on a selected row (3.7 to 1, 4.5 is needed)
            t.muted_foreground = hsla(0.0, 0.0, 0.388, 1.0);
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
    let mut now = UserThemeNow::default();
    if let Some(t) = user {
        apply_user_colors(&t, cx);
        match kept {
            Some((_, images)) => now.images = images,
            None => {
                if let Ok(dir) = settings::themes_dir() {
                    for (i, a) in ThemeArea::ALL.iter().enumerate() {
                        if t.area(*a).image.is_some() {
                            now.images[i] = theme_png(&dir.join(&t.id).join(t.image_file(*a)));
                        }
                    }
                }
            }
        }
        now.id = Some(t.id.clone());
        now.theme = Some(t);
    }
    cx.set_global(now);
}

fn areas_of(t: &UserTheme) -> [AreaPal; 6] {
    let mut out = [AreaPal::default(); 6];
    for (i, a) in ThemeArea::ALL.iter().enumerate() {
        let c = t.area(*a);
        out[i] = AreaPal {
            bg: c.background.map(hex),
            card: c.card.map(hex),
            text: c.text.map(hex),
            muted: c.muted.map(hex),
            selected: c.selected.map(hex),
        };
    }
    out
}

/// The picture of the theme behind a pane, with a layer of the pane colour over it so
/// the text stays readable. Call it on the root of the pane before its children: what
/// comes after is drawn over it. Without a picture the root stays as it is.
pub fn backdrop<E: gpui::ParentElement + gpui::Styled>(root: E, area: ThemeArea, p: &Palette, cx: &App) -> E {
    use gpui::{Styled as _, StyledImage as _};
    // the text colour of the area, also without a picture (p is the area palette)
    let root = root.text_color(p.text);
    let Some(now) = cx.try_global::<UserThemeNow>() else {
        return root;
    };
    let i = ThemeArea::ALL.iter().position(|x| *x == area).unwrap_or(0);
    let (Some(img), Some(t)) = (now.images[i].clone(), now.theme.as_ref()) else {
        return root;
    };
    let veil = t.area(area).veil;
    root.relative()
        .child(
            gpui::img(img)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(gpui::ObjectFit::Cover),
        )
        .child(gpui::div().absolute().inset_0().bg(p.bg.opacity(veil)))
}

/// `top` over `under` as one colour that nothing shines through.
fn solid_over(under: Hsla, top: Hsla) -> Hsla {
    Hsla { a: 1.0, ..Hsla { a: 1.0, ..under }.blend(top) }
}

pub fn palette(cx: &App) -> Palette {
    let t = cx.theme();
    let areas = cx
        .try_global::<UserThemeNow>()
        .and_then(|u| u.theme.as_ref())
        .map(areas_of)
        .unwrap_or_default();
    Palette {
        bg: t.background,
        surface: t.sidebar,
        // a theme gives a see thru one, popups have it as background
        raised: solid_over(t.background, t.list_hover),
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
        areas,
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
    fn a_popup_colour_is_never_see_through() {
        let pink = gpui::hsla(0.9, 0.5, 0.95, 0.4);
        let ink = gpui::hsla(0.9, 0.5, 0.2, 0.08);
        let c = super::solid_over(pink, ink);
        assert_eq!(c.a, 1.0);
        assert!(c.l > 0.8, "{c:?}");
    }

    #[test]
    fn raised_of_a_themed_area_is_solid() {
        // a popup in the reader (adress suggestions) has raised as background
        let pink = AreaPal { bg: Some(hsla(0.94, 0.8, 0.98, 1.0)), ..AreaPal::default() };
        let mut p = Palette { text: hsla(0.9, 0.3, 0.15, 1.0), ..Palette::for_tests() };
        p.areas = [pink; 6];
        let r = p.area(ThemeArea::ALL[0]).raised;
        assert_eq!(r.a, 1.0);
        assert!(r.l < 0.98, "a bit darker then the pink, else no hover to see");
    }

    #[test]
    fn explicit_shades_ignore_the_desktop() {
        assert!(!is_dark(Shade::Light, WindowAppearance::Dark));
        assert!(is_dark(Shade::HighContrast, WindowAppearance::Light));
    }
}
