// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The fonts of the editor and what they become on this screen.

use super::*;

/// The first font of a css list that the system has, else the ui font.
pub struct Fonts {
    pub(super) known: HashMap<String, bool>,
    pub(super) fallback: SharedString,
    /// css lists asked before, every word asks it again on a layout
    pub(super) resolved: std::cell::RefCell<HashMap<String, SharedString>>,
    /// dark page: default black text becomes light, only on screen
    pub dark: bool,
    /// {{KM_...}} variables get a coloured token look (the template editor)
    pub vars: bool,
}

impl Fonts {
    pub fn new(window: &Window) -> Self {
        let names = window.text_system().all_font_names();
        let mut known = HashMap::new();
        for n in names {
            known.insert(n.to_ascii_lowercase(), true);
        }
        Self {
            known,
            fallback: window.text_style().font_family.clone(),
            resolved: std::cell::RefCell::new(HashMap::new()),
            dark: false,
            vars: false,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.known.contains_key(&name.to_ascii_lowercase())
    }

    /// "Aptos,Calibri,sans-serif" to a family the system can draw, remembered.
    pub fn resolve(&self, list: Option<&str>) -> SharedString {
        // no list and an empty one both end on the default
        let key = list.unwrap_or("");
        if let Some(f) = self.resolved.borrow().get(key) {
            return f.clone();
        }
        let f = self.resolve_new(list);
        let mut memo = self.resolved.borrow_mut();
        // a mail with odd font names can not grow it without end
        if memo.len() > 256 {
            memo.clear();
        }
        memo.insert(key.to_owned(), f.clone());
        f
    }

    fn resolve_new(&self, list: Option<&str>) -> SharedString {
        // outlook's default first, then look-alikes that linux usually has
        const DEFAULT: [&str; 7] = [
            "Aptos",
            "Calibri",
            "Carlito",
            "Segoe UI",
            "Noto Sans",
            "Liberation Sans",
            "DejaVu Sans",
        ];
        const SERIF: [&str; 4] = [
            "Times New Roman",
            "Liberation Serif",
            "Noto Serif",
            "DejaVu Serif",
        ];
        const MONO: [&str; 4] = [
            "Courier New",
            "Liberation Mono",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
        ];
        let wanted: Vec<String> = list
            .unwrap_or("")
            .split(',')
            .map(|f| f.trim().trim_matches(['\'', '"']).to_owned())
            .filter(|f| !f.is_empty())
            .collect();
        for w in &wanted {
            let generic: &[&str] = match w.to_ascii_lowercase().as_str() {
                "serif" => &SERIF,
                "monospace" => &MONO,
                "sans-serif" => &DEFAULT,
                // the look-alike, else a saved draft went on to the Arial further in its list
                // and opened again in an other letter than it was typed in
                "aptos" => &["Calibri", "Carlito"],
                "calibri" => &["Carlito"],
                _ => &[],
            };
            if self.has(w) {
                return w.clone().into();
            }
            if let Some(g) = generic.iter().find(|g| self.has(g)) {
                return (*g).into();
            }
        }
        DEFAULT
            .iter()
            .find(|f| self.has(f))
            .map(|f| SharedString::from(*f))
            .unwrap_or_else(|| self.fallback.clone())
    }
}

pub fn pt_to_px(pt: f32) -> Pixels {
    px(pt * 4. / 3.)
}

pub(super) fn hsla(c: u32) -> Hsla {
    rgb(c).into()
}

/// Text colour on the page. On the dark page a dark colour gets lighter so it stays
/// readable, the mail itself keeps the real colour.
pub fn ink(c: u32, dark: bool) -> u32 {
    if !dark {
        return c;
    }
    let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    let luma = (299 * r + 587 * g + 114 * b) / 1000;
    match c {
        0x0563c1 => 0x6cb6ff,
        0x0f4761 => 0x8cc8e8,
        _ if r.max(g).max(b) < 48 => 0xe6e6e6,
        // mix with white so a dark blue or red is still that colour, but readable
        _ if luma < 130 => {
            let up = |v: u32| v + (255 - v) / 2;
            (up(r) << 16) | (up(g) << 8) | up(b)
        }
        _ => c,
    }
}

/// The style of a bullet or number: the one of the first letter, so it has the same
/// size, color and boldness, but no underline, strike or highlight (like word does it).
/// Else the dot of a underlined line was underlined too.
pub(super) fn marker_style(text: Style) -> Style {
    Style {
        underline: false,
        strike: false,
        highlight: None,
        // a line that starts with a link: the dot is no link, so no link line either
        link: None,
        ..text
    }
}

/// A highlight bright enough that light text on it is hard to read (yellow, green...).
pub fn light_marker(c: u32) -> bool {
    let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    (299 * r + 587 * g + 114 * b) / 1000 >= 140
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_draft_opens_in_the_letter_it_was_typed_in() {
        let fonts = |names: &[&str]| Fonts {
            known: names.iter().map(|n| (n.to_ascii_lowercase(), true)).collect(),
            fallback: "Sans".into(),
            resolved: Default::default(),
            dark: false,
            vars: false,
        };
        // what the mail gets on its way out
        let saved = Some("Aptos,Calibri,'Segoe UI',Helvetica,Arial,sans-serif");
        let linux = fonts(&["Carlito", "Arial", "Noto Sans"]);
        assert_eq!(linux.resolve(saved), linux.resolve(None));
        assert_eq!(linux.resolve(saved).as_ref(), "Carlito");
        // no look-alike: the list goes on
        assert_eq!(fonts(&["Arial"]).resolve(saved).as_ref(), "Arial");
        assert_eq!(linux.resolve(Some("Arial")).as_ref(), "Arial");
        // Aptos is no look-alike of Calibri, the next one in the list goes first
        let both = fonts(&["Aptos", "Courier New"]);
        assert_eq!(both.resolve(Some("Calibri,'Courier New'")).as_ref(), "Courier New");
    }
}
