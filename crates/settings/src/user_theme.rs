// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Themes of the user: a json file with colours only, like the static themes of
//! thunderbird. No code, no pictures, so a theme from someone else can not do harm.
//! Every file is checked: size, names, colours as #rrggbb and text that can be read.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// a theme file is small, a bigger one is not a theme
pub const MAX_THEME_BYTES: u64 = 16 * 1024;
/// more files in the folder are not read
pub const MAX_THEMES: usize = 50;
const MAX_NAME: usize = 40;
const MAX_AUTHOR: usize = 60;
const MAX_ID: usize = 40;
/// a file name in the "Not loaded" list is cut after this
const MAX_LABEL: usize = 80;
/// WCAG: normal text needs 4.5, grey text and a button label at least 3
const READABLE: f32 = 4.5;
const READABLE_SOFT: f32 = 3.0;

/// The parts of the window a theme can colour on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeArea {
    TopBar,
    Rail,
    Ribbon,
    Folders,
    List,
    Reader,
}

impl ThemeArea {
    pub const ALL: [ThemeArea; 6] = [
        ThemeArea::TopBar,
        ThemeArea::Rail,
        ThemeArea::Ribbon,
        ThemeArea::Folders,
        ThemeArea::List,
        ThemeArea::Reader,
    ];

    /// the key in the json file
    pub fn key(self) -> &'static str {
        match self {
            ThemeArea::TopBar => "top_bar",
            ThemeArea::Rail => "rail",
            ThemeArea::Ribbon => "ribbon",
            ThemeArea::Folders => "folders",
            ThemeArea::List => "list",
            ThemeArea::Reader => "reader",
        }
    }
}

/// the layer over a picture, so the text on it stays readable: at least this much
pub const MIN_VEIL: f32 = 0.6;
const MAX_VEIL: f32 = 0.95;
const DEFAULT_VEIL: f32 = 0.7;
/// a picture name in a theme: only a file next to the theme, no path
const MAX_IMAGE_NAME: usize = 64;

/// Colours as 0xRRGGBB.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AreaColors {
    pub background: Option<u32>,
    /// cards and bars inside the area (the mail card in the reader), else the background
    pub card: Option<u32>,
    pub text: Option<u32>,
    pub muted: Option<u32>,
    pub selected: Option<u32>,
    /// a picture behind the area, the file name next to the theme file
    pub image: Option<String>,
    /// how much of the background colour lies over the picture, MIN_VEIL to 0.95
    pub veil: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeColors {
    pub background: u32,
    pub surface: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub on_accent: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UserTheme {
    /// the file name without .json
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    pub dark: bool,
    pub colors: ThemeColors,
    /// in the order of ThemeArea::ALL
    pub areas: [AreaColors; 6],
}

impl UserTheme {
    pub fn area(&self, a: ThemeArea) -> &AreaColors {
        let i = ThemeArea::ALL.iter().position(|x| *x == a).unwrap_or(0);
        &self.areas[i]
    }

    /// The file the app keeps of a checked picture: <area>.png in the own folder of the theme.
    pub fn image_file(&self, a: ThemeArea) -> String {
        format!("{}.png", a.key())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTheme {
    name: String,
    #[serde(default)]
    author: Option<String>,
    base: String,
    colors: RawColors,
    #[serde(default)]
    areas: RawAreas,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawColors {
    background: String,
    surface: String,
    border: String,
    text: String,
    muted: String,
    accent: String,
    #[serde(default)]
    on_accent: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawAreas {
    #[serde(default)]
    top_bar: RawArea,
    #[serde(default)]
    rail: RawArea,
    #[serde(default)]
    ribbon: RawArea,
    #[serde(default)]
    folders: RawArea,
    #[serde(default)]
    list: RawArea,
    #[serde(default)]
    reader: RawArea,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawArea {
    background: Option<String>,
    card: Option<String>,
    text: Option<String>,
    muted: Option<String>,
    selected: Option<String>,
    image: Option<String>,
    veil: Option<f32>,
}

/// Names windows keeps for devices: a file con.png or nul.json is not a file there.
fn device_name(stem: &str) -> bool {
    let s = stem.split('.').next().unwrap_or(stem).to_ascii_lowercase();
    matches!(s.as_str(), "con" | "prn" | "aux" | "nul")
        || (s.len() == 4
            && (s.starts_with("com") || s.starts_with("lpt"))
            && s.as_bytes()[3].is_ascii_digit())
}

/// Characters you do not see but that change how text shows: the direction marks
/// (a name can look like an other name with them), zero width, the soft hyphen, and
/// the blank looking ones (hangul fillers, blank braille, tags, variation selectors).
pub fn hidden_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180e}' | '\u{2028}' | '\u{2029}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
        )
        || ('\u{200b}'..='\u{200f}').contains(&c)
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2060}'..='\u{206f}').contains(&c)
        || ('\u{fe00}'..='\u{fe0f}').contains(&c)
        || ('\u{fff9}'..='\u{fffb}').contains(&c)
        || ('\u{e0000}'..='\u{e01ef}').contains(&c)
}

/// A picture name as a theme may give it: a plain file name, png, jpg or gif.
pub fn image_name_ok(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.len() <= MAX_IMAGE_NAME
        && !device_name(&lower)
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && [".png", ".jpg", ".jpeg", ".gif"].iter().any(|x| lower.ends_with(x))
}

/// "#1f2430" -> 0x1f2430. Only this form, so a file can not smuggle anything in.
pub fn parse_hex(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

fn luminance(rgb: u32) -> f32 {
    let lin = |c: u32| {
        let c = c as f32 / 255.0;
        if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin((rgb >> 16) & 0xff) + 0.7152 * lin((rgb >> 8) & 0xff) + 0.0722 * lin(rgb & 0xff)
}

/// The contrast between two colours, 1 (the same) to 21 (black on white).
pub fn contrast(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    let (hi, lo) = if x > y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

/// A name to show: one line, no control characters, not to long.
fn clean_text(s: &str, max: usize, what: &str) -> Result<String, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    if t.chars().any(hidden_char) {
        return Err(format!("the {what} has hidden or control characters"));
    }
    if t.chars().count() > max {
        return Err(format!("the {what} is longer than {max} characters"));
    }
    Ok(t.to_owned())
}

fn color(s: &str, key: &str) -> Result<u32, String> {
    parse_hex(s).ok_or_else(|| format!("{key} is not a colour like #1f2430"))
}

fn opt_color(s: &Option<String>, key: &str) -> Result<Option<u32>, String> {
    s.as_deref().map(|v| color(v, key)).transpose()
}

fn readable(fg: u32, bg: u32, min: f32, what: &str) -> Result<(), String> {
    let c = contrast(fg, bg);
    if c < min {
        return Err(format!("{what} can not be read well (contrast {c:.1}, needs {min})"));
    }
    Ok(())
}

fn area(raw: &RawArea, key: &str, base: &ThemeColors) -> Result<AreaColors, String> {
    let k = |f: &str| format!("areas.{key}.{f}");
    let a = AreaColors {
        background: opt_color(&raw.background, &k("background"))?,
        card: opt_color(&raw.card, &k("card"))?,
        text: opt_color(&raw.text, &k("text"))?,
        muted: opt_color(&raw.muted, &k("muted"))?,
        selected: opt_color(&raw.selected, &k("selected"))?,
        image: match &raw.image {
            Some(n) if image_name_ok(n) => Some(n.clone()),
            Some(_) => return Err(format!("{} must be a file name like folders.png", k("image"))),
            None => None,
        },
        veil: match raw.veil {
            Some(v) if (MIN_VEIL..=MAX_VEIL).contains(&v) => v,
            Some(_) => return Err(format!("{} must be {MIN_VEIL} to {MAX_VEIL}", k("veil"))),
            None => DEFAULT_VEIL,
        },
    };
    // the text of the area on its own background, also when only one of them changes
    let bg = a.background.unwrap_or(base.background);
    let text = a.text.unwrap_or(base.text);
    readable(text, bg, READABLE, &format!("the text in {key}"))?;
    readable(text, a.card.unwrap_or(bg), READABLE, &format!("the text on the cards in {key}"))?;
    let muted = a.muted.unwrap_or(base.muted);
    readable(muted, bg, READABLE_SOFT, &format!("the grey text in {key}"))?;
    readable(muted, a.card.unwrap_or(bg), READABLE_SOFT, &format!("the grey text on the cards in {key}"))?;
    if let Some(sel) = a.selected {
        readable(text, sel, READABLE, &format!("the text on a selected line in {key}"))?;
    }
    Ok(a)
}

/// A file name for the "Not loaded" list: no hidden marks, not too long.
fn file_label(path: &std::path::Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let clean: String = name.chars().filter(|c| !c.is_control() && !hidden_char(*c)).collect();
    match clean.char_indices().nth(MAX_LABEL) {
        Some((i, _)) => format!("{}…", &clean[..i]),
        None => clean,
    }
}

/// One theme from its json text. The id is the file name, checked by the caller.
pub fn parse_theme(id: &str, text: &str) -> Result<UserTheme, String> {
    // not the text of serde: it repeats a unknown field name of the file, and that
    // name came from a stranger (hidden marks, 16 KB long)
    let raw: RawTheme = serde_json::from_str(text).map_err(|e| {
        format!("not a theme file (wrong or unknown field at line {}, column {})", e.line(), e.column())
    })?;
    let name = clean_text(&raw.name, MAX_NAME, "name")?;
    let author = raw.author.as_deref().map(|a| clean_text(a, MAX_AUTHOR, "author")).transpose()?;
    let dark = match raw.base.as_str() {
        "dark" => true,
        "light" => false,
        _ => return Err("base must be \"light\" or \"dark\"".into()),
    };
    let c = &raw.colors;
    let accent = color(&c.accent, "colors.accent")?;
    // no label colour given: black or white, what reads best on the accent
    let on_accent = match &c.on_accent {
        Some(v) => color(v, "colors.on_accent")?,
        None if contrast(0x000000, accent) >= contrast(0xffffff, accent) => 0x000000,
        None => 0xffffff,
    };
    let colors = ThemeColors {
        background: color(&c.background, "colors.background")?,
        surface: color(&c.surface, "colors.surface")?,
        border: color(&c.border, "colors.border")?,
        text: color(&c.text, "colors.text")?,
        muted: color(&c.muted, "colors.muted")?,
        accent,
        on_accent,
    };
    readable(colors.text, colors.background, READABLE, "the text")?;
    readable(colors.text, colors.surface, READABLE, "the text on the surface")?;
    readable(colors.muted, colors.background, READABLE_SOFT, "the grey text")?;
    readable(colors.on_accent, colors.accent, READABLE_SOFT, "the text on the accent")?;
    readable(colors.muted, colors.surface, READABLE_SOFT, "the grey text on the surface")?;
    // buttons, links and the focus ring are in the accent: they must stand out
    readable(colors.accent, colors.background, READABLE_SOFT, "the accent on the background")?;
    readable(colors.accent, colors.surface, READABLE_SOFT, "the accent on the surface")?;
    let r = &raw.areas;
    let areas = [
        area(&r.top_bar, "top_bar", &colors)?,
        area(&r.rail, "rail", &colors)?,
        area(&r.ribbon, "ribbon", &colors)?,
        area(&r.folders, "folders", &colors)?,
        area(&r.list, "list", &colors)?,
        area(&r.reader, "reader", &colors)?,
    ];
    Ok(UserTheme { id: id.to_owned(), name, author, dark, colors, areas })
}

/// The folder with the theme files: <config>/addons/themes.
pub fn themes_dir() -> Result<PathBuf, crate::SettingsError> {
    let config = crate::project_dirs()?.config_dir().to_path_buf();
    let dir = addons_themes(&config);
    // the moves one time per run, not on every read of the folder
    static MOVED: std::sync::Once = std::sync::Once::new();
    MOVED.call_once(|| {
        move_old_themes(&config.join("themes"), &dir);
        move_flat_themes(&dir);
    });
    Ok(dir)
}

/// Each theme has its own folder: <themes>/<id>/ with this file, its pictures as
/// <area>.png and maybe SOURCE_FILE.
pub const THEME_FILE: &str = "theme.json";
/// What the gallery gave at the install (the sums of its files), for the update check.
pub const SOURCE_FILE: &str = "source.json";
/// The previews of the gallery: a cache, a name no theme id can have.
pub const GALLERY_CACHE: &str = ".gallery";

/// The own folder of a theme, None for an id that is no clean name.
pub fn theme_folder(dir: &Path, id: &str) -> Option<PathBuf> {
    (theme_id(id).as_deref() == Some(id)).then(|| dir.join(id))
}

fn real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).map(|m| m.is_dir()).unwrap_or(false)
}

/// The folder of a theme, made when it is not there. A link or a file with that
/// name is refused, a theme never gets written somewhere else.
pub fn make_theme_folder(dir: &Path, id: &str) -> Result<PathBuf, String> {
    let folder = theme_folder(dir, id).ok_or("not a theme name")?;
    match std::fs::symlink_metadata(&folder) {
        Ok(m) if m.is_dir() => Ok(folder),
        Ok(_) => Err(format!("{id} in the themes folder is no folder")),
        Err(_) => {
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            Ok(folder)
        }
    }
}

/// Up to 0.4.71 all themes lay flat in the folder: <id>.json, <id>.<area>.png and
/// previews/<id>.png. Each one moves to its own folder, never over something that is there.
fn move_flat_themes(dir: &Path) {
    let cache = dir.join(GALLERY_CACHE);
    if real_dir(&dir.join("previews")) && std::fs::symlink_metadata(&cache).is_err() {
        let _ = std::fs::rename(dir.join("previews"), &cache);
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        let plain = std::fs::symlink_metadata(&path).map(|m| m.is_file()).unwrap_or(false);
        if !plain || path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(folder) = theme_folder(dir, &stem) else { continue };
        if std::fs::symlink_metadata(&folder).is_ok() || std::fs::create_dir(&folder).is_err() {
            continue;
        }
        let _ = std::fs::rename(&path, folder.join(THEME_FILE));
        for a in ThemeArea::ALL {
            let old = dir.join(format!("{stem}.{}.png", a.key()));
            if std::fs::symlink_metadata(&old).map(|m| m.is_file()).unwrap_or(false) {
                let _ = std::fs::rename(&old, folder.join(format!("{}.png", a.key())));
            }
        }
    }
}

/// <config>/addons/themes, other add-on kinds get there own folder next to it later
fn addons_themes(config: &std::path::Path) -> PathBuf {
    config.join("addons").join("themes")
}

/// Versions before 0.4.69 kept themes in <config>/themes: that folder moves one time
/// to the new place. Never when the new folder is allready there, nothing gets overwritten.
fn move_old_themes(old: &std::path::Path, new: &std::path::Path) {
    let is_dir = std::fs::symlink_metadata(old).map(|m| m.is_dir()).unwrap_or(false);
    if !is_dir || std::fs::symlink_metadata(new).is_ok() {
        return;
    }
    if let Some(parent) = new.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let _ = std::fs::rename(old, new);
}

/// A file name as theme id: a-z, 0-9 and -, at most MAX_ID. None: not usable.
pub fn theme_id(stem: &str) -> Option<String> {
    let mut id = String::new();
    for ch in stem.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            id.push(ch);
        } else if !id.ends_with('-') {
            id.push('-');
        }
    }
    let id: String = id.trim_matches('-').chars().take(MAX_ID).collect();
    let id = id.trim_end_matches('-').to_owned();
    // "previews" was the cache folder up to 0.4.71, the move at start would take it
    (!id.is_empty() && !device_name(&id) && id != "previews").then_some(id)
}

fn read_small(path: &Path) -> Result<String, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    // a link could point anywhere, a theme is a plain file
    if !meta.is_file() {
        return Err("not a plain file".into());
    }
    if meta.len() > MAX_THEME_BYTES {
        return Err(format!("bigger than {} kB", MAX_THEME_BYTES / 1024));
    }
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

/// The one theme the settings point at. The id is checked again: it is a folder name.
pub fn load_theme(dir: &Path, id: &str) -> Result<UserTheme, String> {
    let folder = theme_folder(dir, id).ok_or("not a theme name")?;
    if !real_dir(&folder) {
        return Err("no folder for this theme".into());
    }
    parse_theme(id, &read_small(&folder.join(THEME_FILE))?)
}

/// All themes in the folder, sorted on name, and the files that are not good with why.
pub fn load_themes(dir: &Path) -> (Vec<UserTheme>, Vec<(String, String)>) {
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (ok, bad);
    };
    // a folder per theme, the dot ones (the gallery cache) are ours and no theme
    let mut folders: Vec<PathBuf> = Vec::new();
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if real_dir(&path) {
            folders.push(path);
        } else if path.extension().is_some_and(|x| x == "json") {
            bad.push((file_label(&path), "a theme goes in its own folder: <name>/theme.json".into()));
        }
    }
    folders.sort();
    if folders.len() > MAX_THEMES {
        for path in &folders[MAX_THEMES..] {
            let file = file_label(path);
            bad.push((file, format!("more than {MAX_THEMES} themes, this one is not read")));
        }
    }
    for path in folders.into_iter().take(MAX_THEMES) {
        let file = file_label(&path);
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        // only names theme_id keeps as they are, so the id is the folder name
        let id = match theme_id(&name) {
            Some(id) if id == name => id,
            _ => {
                bad.push((file, format!("the folder name may only have a-z, 0-9 and -, at most {MAX_ID} long")));
                continue;
            }
        };
        match read_small(&path.join(THEME_FILE)).and_then(|t| parse_theme(&id, &t)) {
            Ok(t) => ok.push(t),
            Err(e) => bad.push((file, e)),
        }
    }
    ok.sort_by_key(|t| t.name.to_lowercase());
    (ok, bad)
}

/// A theme file picked by the user: checked first, then copied into the folder under
/// a clean name. A theme with that name is replaced (a new version of it).
pub fn import_theme(src: &Path, dir: &Path) -> Result<UserTheme, String> {
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let id = theme_id(&stem).unwrap_or_else(|| "theme".into());
    store_theme(&id, &read_small(src)?, dir)
}

/// Theme text that was read once: checked, then written under the id. The caller
/// keeps using the same text, so a file that changes meanwhile changes nothing.
pub fn store_theme(id: &str, text: &str, dir: &Path) -> Result<UserTheme, String> {
    if theme_id(id).as_deref() != Some(id) {
        return Err("not a theme name".into());
    }
    let theme = parse_theme(id, text)?;
    let folder = make_theme_folder(dir, id)?;
    let dest = folder.join(THEME_FILE);
    let tmp = folder.join(".theme.json.tmp");
    // a left over tmp (or a link planted there) goes first, create_new then refuses links
    let _ = std::fs::remove_file(&tmp);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
        .and_then(|()| std::fs::rename(&tmp, &dest));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r##"{
        "name": "Harbour Night",
        "author": "Test",
        "base": "dark",
        "colors": {
            "background": "#1f2430", "surface": "#262c3a", "border": "#3a4256",
            "text": "#e6e9ef", "muted": "#a7adba", "accent": "#5fb3b3"
        },
        "areas": {
            "folders": { "background": "#151922", "selected": "#2d3a4a" },
            "reader": { "background": "#f4f1ea", "card": "#ffffff", "text": "#1a1a1a", "muted": "#555555" }
        }
    }"##;

    #[test]
    fn a_good_theme_with_areas() {
        let t = parse_theme("harbour", GOOD).unwrap();
        assert!(t.dark);
        assert_eq!(t.colors.accent, 0x5fb3b3);
        // no label colour given: black reads better on this light teal
        assert_eq!(t.colors.on_accent, 0x000000);
        assert_eq!(t.area(ThemeArea::Folders).background, Some(0x151922));
        assert_eq!(t.area(ThemeArea::Reader).card, Some(0xffffff));
        let list = t.area(ThemeArea::List);
        assert_eq!((list.background, list.image.as_deref(), list.veil), (None, None, 0.7));
        assert_eq!(t.image_file(ThemeArea::Reader), "reader.png");
    }

    #[test]
    fn pictures_only_as_a_plain_file_name() {
        assert!(image_name_ok("folders.png"));
        assert!(image_name_ok("My_Sea-2.JPEG"));
        for bad in ["../x.png", "/etc/x.png", "a/b.png", ".hidden.png", "x.svg", "x.png.exe", "x"] {
            assert!(!image_name_ok(bad), "{bad}");
        }
        let with = |img: &str, veil: &str| {
            GOOD.replace("\"selected\": \"#2d3a4a\"", &format!("\"selected\": \"#2d3a4a\", \"image\": \"{img}\", \"veil\": {veil}"))
        };
        let t = parse_theme("h", &with("sea.jpg", "0.7")).unwrap();
        assert_eq!(t.area(ThemeArea::Folders).image.as_deref(), Some("sea.jpg"));
        assert!(parse_theme("h", &with("../sea.jpg", "0.7")).is_err());
        // too thin a layer: text over a picture can not be checked, so a minimum
        assert!(parse_theme("h", &with("sea.jpg", "0.1")).is_err());
        assert!(parse_theme("h", &with("sea.jpg", "0.5")).is_err());
        assert!(!image_name_ok("con.png") && !image_name_ok("NUL.jpg") && !image_name_ok("com1.png"));
    }

    #[test]
    fn hidden_marks_and_device_names_are_refused() {
        // a right-to-left mark turns how the name shows around
        let spoof = GOOD.replacen("\"name\": \"", "\"name\": \"\u{202e}", 1);
        assert!(parse_theme("h", &spoof).unwrap_err().contains("hidden"));
        assert_eq!(theme_id("con"), None);
        assert_eq!(theme_id("lpt3"), None);
        assert_eq!(theme_id("console").as_deref(), Some("console"));
        assert_eq!(theme_id("previews"), None);
        for blank in ["\u{3164}\u{3164}", "Kopermail\u{e0041}", "a\u{fe0f}b", "\u{2800}"] {
            assert!(blank.chars().any(hidden_char), "{blank:?}");
        }
    }

    #[test]
    fn store_writes_the_text_that_was_checked() {
        let dir = tempfile::tempdir().unwrap();
        let t = store_theme("harbour", GOOD, dir.path()).unwrap();
        assert_eq!(t.id, "harbour");
        assert_eq!(std::fs::read_to_string(dir.path().join("harbour").join(THEME_FILE)).unwrap(), GOOD);
        assert!(store_theme("../x", GOOD, dir.path()).is_err());
        assert!(!dir.path().join("harbour").join(".theme.json.tmp").exists());
        // a file where the folder of a theme should be: refused, not written over
        std::fs::write(dir.path().join("pier"), "x").unwrap();
        assert!(store_theme("pier", GOOD, dir.path()).is_err());
    }

    #[test]
    fn only_hex_colours() {
        assert_eq!(parse_hex("#00ff7f"), Some(0x00ff7f));
        for bad in ["00ff7f", "#0f7", "#00ff7g", "#00ff7f00", "red", "#+0ff7f"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn unreadable_text_is_refused() {
        let grey = GOOD.replace("\"text\": \"#e6e9ef\"", "\"text\": \"#2a2f3a\"");
        assert!(parse_theme("x", &grey).unwrap_err().contains("can not be read"));
        // only the area changes its background: the text of the theme no longer reads there
        let pale = GOOD.replace("\"background\": \"#151922\"", "\"background\": \"#f0f0f0\"");
        assert!(parse_theme("x", &pale).unwrap_err().contains("folders"));
    }

    #[test]
    fn unknown_keys_and_bad_values_are_refused() {
        assert!(parse_theme("x", &GOOD.replace("\"author\"", "\"script\"")).is_err());
        assert!(parse_theme("x", &GOOD.replace("\"dark\"", "\"dim\"")).is_err());
        assert!(parse_theme("x", "[]").is_err());
        let long = GOOD.replace("Harbour Night", &"n".repeat(41));
        assert!(parse_theme("x", &long).unwrap_err().contains("longer"));
    }

    #[test]
    fn file_names_become_clean_ids() {
        assert_eq!(theme_id("Harbour Night (v2)").as_deref(), Some("harbour-night-v2"));
        assert_eq!(theme_id("../../etc/passwd").as_deref(), Some("etc-passwd"));
        assert_eq!(theme_id("..."), None);
    }

    #[test]
    fn the_folder_keeps_good_ones_and_says_why_for_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let put = |folder: &str, text: &str| {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
            std::fs::write(dir.path().join(folder).join(THEME_FILE), text).unwrap();
        };
        put("harbour", GOOD);
        put("broken", "{");
        put("Bad Name", GOOD);
        put("big", &" ".repeat(MAX_THEME_BYTES as usize + 1));
        std::fs::create_dir_all(dir.path().join("empty")).unwrap();
        std::fs::write(dir.path().join("loose.json"), GOOD).unwrap();
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.path().join(GALLERY_CACHE)).unwrap();
        let (ok, bad) = load_themes(dir.path());
        assert_eq!(ok.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["harbour"]);
        // broken, bad name, big, empty and the loose json
        assert_eq!(bad.len(), 5);
    }

    #[test]
    fn import_checks_then_copies_under_a_clean_name() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        let src = from.path().join("Harbour Night.json");
        std::fs::write(&src, GOOD).unwrap();
        let t = import_theme(&src, to.path()).unwrap();
        assert_eq!(t.id, "harbour-night");
        assert!(to.path().join("harbour-night").join(THEME_FILE).is_file());
        let bad = from.path().join("bad.json");
        std::fs::write(&bad, "{}").unwrap();
        assert!(import_theme(&bad, to.path()).is_err());
        assert!(!to.path().join("bad").exists());
    }

    #[test]
    fn flat_themes_move_each_to_their_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("harbour.json"), GOOD).unwrap();
        std::fs::write(d.join("harbour.folders.png"), "p").unwrap();
        std::fs::create_dir_all(d.join("previews")).unwrap();
        std::fs::write(d.join("previews").join("harbour.png"), "v").unwrap();
        // allready a folder with that name: the flat one stays where it is
        std::fs::write(d.join("pier.json"), GOOD).unwrap();
        std::fs::create_dir_all(d.join("pier")).unwrap();
        move_flat_themes(d);
        assert_eq!(std::fs::read_to_string(d.join("harbour").join(THEME_FILE)).unwrap(), GOOD);
        assert!(d.join("harbour").join("folders.png").is_file());
        assert!(!d.join("harbour.json").exists() && !d.join("harbour.folders.png").exists());
        assert!(d.join(GALLERY_CACHE).join("harbour.png").is_file());
        assert!(d.join("pier.json").is_file());
        let (ok, _) = load_themes(d);
        assert_eq!(ok.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["harbour"]);
    }

    #[test]
    fn old_themes_folder_moves_to_addons_once() {
        let cfg = tempfile::tempdir().unwrap();
        let old = cfg.path().join("themes");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a.json"), "{}").unwrap();
        let new = addons_themes(cfg.path());
        move_old_themes(&old, &new);
        assert!(new.join("a.json").exists());
        assert!(!old.exists());
        // a second old folder does not overwrite the new one
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("b.json"), "{}").unwrap();
        move_old_themes(&old, &new);
        assert!(!new.join("b.json").exists());
        assert!(old.join("b.json").exists());
    }
}
