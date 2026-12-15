//! Dates of the gallery themes for sorting the add-ons: when a theme came out and
//! when it was changed last. They come from themes/dates.json, signed like the index
//! (themes/dates.sh makes it from git, sign.sh signs it). A separate file so older
//! versions of the app, with a strict index reader, keep reading the index.

use std::collections::HashMap;

use serde::Deserialize;

use crate::theme_files::GalleryTheme;

const MAX_DATES: usize = 64 * 1024;

/// how the add-on cards are ordered
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddonSort {
    #[default]
    Name,
    /// newest release first
    Released,
    /// last changed first
    Updated,
}

impl AddonSort {
    pub const ALL: [AddonSort; 3] = [AddonSort::Name, AddonSort::Released, AddonSort::Updated];

    pub fn label(self) -> &'static str {
        match self {
            AddonSort::Name => "Name",
            AddonSort::Released => "Newest",
            AddonSort::Updated => "Recently updated",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dates {
    pub released: Option<String>,
    pub updated: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDates {
    themes: HashMap<String, RawDate>,
}

#[derive(Deserialize)]
struct RawDate {
    #[serde(default)]
    released: Option<String>,
    #[serde(default)]
    updated: Option<String>,
}

/// only YYYY-MM-DD with sane numbers, then a plain string compare sorts right
fn date_ok(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| s.get(r).and_then(|t| t.parse::<u32>().ok());
    matches!(
        (num(0..4), num(5..7), num(8..10)),
        (Some(y), Some(m), Some(d)) if (2000..=2200).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
    ) && s.bytes().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// the dates per theme id, a bad date is left out (no date sorts last)
pub fn parse_dates(bytes: &[u8]) -> HashMap<String, Dates> {
    let Ok(raw) = serde_json::from_slice::<RawDates>(bytes) else {
        return HashMap::new();
    };
    raw.themes
        .into_iter()
        .take(200)
        .filter(|(id, _)| settings::theme_id(id).as_deref() == Some(id.as_str()))
        .map(|(id, d)| {
            let keep = |v: Option<String>| v.filter(|s| date_ok(s));
            (id, Dates { released: keep(d.released), updated: keep(d.updated) })
        })
        .collect()
}

/// put the dates on the themes of the list
pub fn with_dates(list: Vec<GalleryTheme>, dates: &HashMap<String, Dates>) -> Vec<GalleryTheme> {
    list.into_iter()
        .map(|t| {
            let d = dates.get(&t.id).cloned().unwrap_or_default();
            GalleryTheme { released: d.released, updated: d.updated, ..t }
        })
        .collect()
}

/// the dates from github, only with a good signature. Any trouble: no dates, the
/// gallery itself still works
pub async fn fetch_dates() -> HashMap<String, Dates> {
    let Ok(bytes) = crate::theme_files::download("dates.json", MAX_DATES).await else {
        return HashMap::new();
    };
    let Ok(sig) = crate::theme_files::download("dates.json.sig", 1024).await else {
        return HashMap::new();
    };
    if crate::theme_files::signed_by_us(&bytes, &sig).is_err() {
        tracing::warn!("theme dates not signed by kopermail, not used");
        return HashMap::new();
    }
    parse_dates(&bytes)
}

/// the key a list is ordered on; newest first for the dates, no date at the end
pub fn order<T>(items: &mut [T], sort: AddonSort, name: impl Fn(&T) -> String, dates: impl Fn(&T) -> Dates) {
    match sort {
        AddonSort::Name => items.sort_by_key(|t| name(t).to_lowercase()),
        AddonSort::Released | AddonSort::Updated => items.sort_by(|a, b| {
            let pick = |t: &T| {
                let d = dates(t);
                if sort == AddonSort::Released { d.released } else { d.updated.or(d.released) }
            };
            // Some > None, so b vs a puts the newest first and no date last
            pick(b).cmp(&pick(a)).then_with(|| name(a).to_lowercase().cmp(&name(b).to_lowercase()))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_dates() {
        assert!(date_ok("2026-12-15"));
        for bad in ["2026-13-01", "2026-1-15", "26-12-15xx", "2026-12-1a", "", "1999-01-01", "2026/12/15"] {
            assert!(!date_ok(bad), "{bad}");
        }
    }

    #[test]
    fn parse_keeps_good_and_drops_bad() {
        let d = parse_dates(
            br#"{"themes":{"sea":{"released":"2026-12-10","updated":"nope"},"Bad Id!":{"released":"2026-12-10"}}}"#,
        );
        assert_eq!(d.len(), 1);
        assert_eq!(d["sea"], Dates { released: Some("2026-12-10".into()), updated: None });
        assert!(parse_dates(b"not json").is_empty());
    }

    #[test]
    fn sorting() {
        let items = [("b", Some("2026-12-11")), ("a", Some("2026-12-10")), ("c", None), ("d", Some("2026-12-11"))];
        let mut v = items.to_vec();
        let dates = |t: &(&str, Option<&str>)| Dates { released: t.1.map(Into::into), updated: None };
        order(&mut v, AddonSort::Name, |t| t.0.to_owned(), dates);
        assert_eq!(v.iter().map(|t| t.0).collect::<String>(), "abcd");
        order(&mut v, AddonSort::Released, |t| t.0.to_owned(), dates);
        assert_eq!(v.iter().map(|t| t.0).collect::<String>(), "bdac");
        // updated falls back on released
        order(&mut v, AddonSort::Updated, |t| t.0.to_owned(), dates);
        assert_eq!(v.iter().map(|t| t.0).collect::<String>(), "bdac");
    }

    #[test]
    fn the_file_in_the_repo_reads() {
        let d = parse_dates(include_bytes!("../../../themes/dates.json"));
        assert!(!d.is_empty());
        assert!(d.values().all(|x| x.released.is_some()));
    }
}
