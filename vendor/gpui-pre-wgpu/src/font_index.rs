//! Kopermail: the list of the system fonts, kept in a file between two starts.
//!
//! With 2000 fonts the scan opens 2000 files. 100 ms when they are in memory, a whole second
//! when they have to come from the disk, and the first text waits for it. The index has the
//! answers of the scan, so a next start opens only the fonts it draws with.
//!
//! The index counts only when the font folders and the files of fontconfig have the same
//! time as when it was made (a font that comes or goes changes the time of its folder). A
//! font file that was overwritten in place is found by `changed`, that runs later in the
//! background. Anything strange in the file: no index, and the normal scan runs.

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use cosmic_text::{
    Stretch, Style, Weight,
    fontdb::{Database, FaceInfo, Family, ID, Language, Source},
};

const HEAD: &str = "kopermail font index 2";
/// more then this is not a index of ours
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DIRS: usize = 5000;
const MAX_DEPTH: usize = 8;
/// what changes the answer of fontconfig without a file that changes
const ENV: &[&str] = &[
    "HOME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "FC_LANG",
    "FONTCONFIG_FILE",
    "FONTCONFIG_PATH",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
];

pub(crate) type Axes = HashMap<ID, Option<(f32, f32)>>;

/// time and size of a file or folder, "-" when it is not there
type Stamp = String;

/// What the scan found.
pub(crate) struct Fonts {
    pub db: Database,
    /// the weight range of each face, None: not a variable font
    pub axes: Axes,
    /// what fc-match gave for the ui font, empty: nothing
    pub desktop: String,
    /// `number_of` the files fontconfig knows
    pub known: u64,
}

/// The index of the last time, with the font files for `changed`.
pub(crate) struct Loaded {
    pub fonts: Fonts,
    pub files: Vec<(PathBuf, Stamp)>,
}

fn stamp(path: &Path) -> Stamp {
    let Ok(meta) = std::fs::metadata(path) else {
        return "-".into();
    };
    let time = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    // the size of a folder says nothing
    format!("{time}:{}", if meta.is_dir() { 0 } else { meta.len() })
}

fn folders_under(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_DIRS {
        return;
    }
    out.push(dir.to_owned());
    if depth >= MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // a link to a folder counts too, the scan follows it
        let folder = entry.file_type().is_ok_and(|t| {
            t.is_dir() || (t.is_symlink() && std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir()))
        });
        if folder {
            folders_under(&entry.path(), depth + 1, out);
        }
    }
}

/// The folders and files to look at, with their time of now. Asked BEFORE the scan: a font
/// that comes in while the scan runs then gives a other time, and a new scan next start.
pub(crate) fn watch_list() -> Vec<(PathBuf, Stamp)> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let under = |var: &str, rest: &str| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(rest)))
    };
    let mut roots = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        // fonts of the system inside a flatpak
        PathBuf::from("/run/host/fonts"),
        PathBuf::from("/run/host/user-fonts"),
    ];
    roots.extend(home.as_ref().map(|h| h.join(".fonts")));
    roots.extend(under("XDG_DATA_HOME", ".local/share").map(|d| d.join("fonts")));
    let mut all = Vec::new();
    for root in roots {
        folders_under(&root, 0, &mut all);
    }
    let mut configs = vec![PathBuf::from("/etc/fonts")];
    configs.extend(under("XDG_CONFIG_HOME", ".config").map(|d| d.join("fontconfig")));
    for config in configs {
        all.extend(["", "fonts.conf", "local.conf", "conf.d"].map(|f| config.join(f)));
    }
    all.extend(home.map(|h| h.join(".fonts.conf")));
    all.into_iter().map(|p| (stamp(&p), p)).map(|(s, p)| (p, s)).collect()
}

/// Adds the fnv number of each line: the order of the lines does not count.
pub(crate) fn number_of(lines: &[u8]) -> u64 {
    lines.split(|b| *b == b'\n').filter(|l| !l.is_empty()).fold(0, |sum, line| {
        let one = line.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
        sum.wrapping_add(one)
    })
}

fn env_line() -> String {
    ENV.iter().fold(String::new(), |mut line, name| {
        let _ = write!(line, "{name}={:?} ", std::env::var_os(name));
        line
    })
}

/// None for what can not stand in a line of the file
fn plain(text: &str) -> Option<&str> {
    (!text.contains(['\t', '\n', '\r'])).then_some(text)
}

fn file_of(face: &FaceInfo) -> Option<&Path> {
    match &face.source {
        Source::File(path) | Source::SharedFile(path, _) => Some(path),
        Source::Binary(_) => None,
    }
}

const GENERIC: [Family<'static>; 5] = [
    Family::Serif,
    Family::SansSerif,
    Family::Monospace,
    Family::Cursive,
    Family::Fantasy,
];

const WIDTHS: [Stretch; 9] = [
    Stretch::UltraCondensed,
    Stretch::ExtraCondensed,
    Stretch::Condensed,
    Stretch::SemiCondensed,
    Stretch::Normal,
    Stretch::SemiExpanded,
    Stretch::Expanded,
    Stretch::ExtraExpanded,
    Stretch::UltraExpanded,
];

const STYLES: [Style; 3] = [Style::Normal, Style::Italic, Style::Oblique];

/// The text of the index. None when something in it can not be kept (a font from memory, a
/// name with a tab in it): then there is simply no index.
pub(crate) fn to_text(fonts: &Fonts, watch: &[(PathBuf, Stamp)]) -> Option<String> {
    let mut out = format!("{HEAD}\nenv\t{}\n", plain(&env_line())?);
    let mut watch = watch.to_vec();
    let mut files: Vec<&Path> = Vec::new();
    let mut place: HashMap<&Path, usize> = HashMap::new();
    for face in fonts.db.faces() {
        let path = file_of(face)?;
        place.entry(path).or_insert_with(|| {
            files.push(path);
            files.len() - 1
        });
        // a font in a folder that only the config of the user names
        if let Some(dir) = path.parent()
            && !watch.iter().any(|(p, _)| p == dir)
        {
            watch.push((dir.to_owned(), stamp(dir)));
        }
    }
    for (path, stamp) in &watch {
        let _ = writeln!(out, "watch\t{stamp}\t{}", plain(path.to_str()?)?);
    }
    for path in &files {
        let _ = writeln!(out, "file\t{}\t{}", stamp(path), plain(path.to_str()?)?);
    }
    out.push_str("names");
    for family in &GENERIC {
        let _ = write!(out, "\t{}", plain(fonts.db.family_name(family))?);
    }
    let _ = writeln!(out, "\ndesktop\t{}\nknown\t{}", plain(&fonts.desktop)?, fonts.known);
    for face in fonts.db.faces() {
        let axis = match fonts.axes.get(&face.id)? {
            Some((min, max)) => format!("{min}:{max}"),
            None => "-".into(),
        };
        let _ = write!(
            out,
            "face\t{}\t{}\t{}\t{}\t{}\t{}\t{axis}\t{}",
            place.get(file_of(face)?)?,
            face.index,
            STYLES.iter().position(|s| *s == face.style)?,
            face.weight.0,
            WIDTHS.iter().position(|w| *w == face.stretch)?,
            u8::from(face.monospaced),
            plain(&face.post_script_name)?,
        );
        for (name, language) in &face.families {
            let english = u8::from(*language == Language::English_UnitedStates);
            let _ = write!(out, "\t{english}{}", plain(name)?);
        }
        out.push('\n');
    }
    // the last line tells that the file is whole
    let _ = writeln!(out, "end\t{}", fonts.db.len());
    Some(out)
}

fn face_of(fields: &str, files: &[(PathBuf, Stamp)]) -> Option<(FaceInfo, Option<(f32, f32)>)> {
    let mut f = fields.split('\t');
    let path = &files.get(f.next()?.parse::<usize>().ok()?)?.0;
    let index = f.next()?.parse().ok()?;
    let style = *STYLES.get(f.next()?.parse::<usize>().ok()?)?;
    let weight = Weight(f.next()?.parse().ok()?);
    let stretch = *WIDTHS.get(f.next()?.parse::<usize>().ok()?)?;
    let monospaced = match f.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let axis = match f.next()? {
        "-" => None,
        range => {
            let (min, max) = range.split_once(':')?;
            Some((min.parse().ok()?, max.parse().ok()?))
        }
    };
    let post_script_name = f.next()?.to_owned();
    let families = f
        .map(|name| match name.split_at_checked(1)? {
            ("1", name) => Some((name.to_owned(), Language::English_UnitedStates)),
            ("0", name) => Some((name.to_owned(), Language::Unknown)),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let info = FaceInfo {
        // the database gives it a real one
        id: ID::dummy(),
        source: Source::File(path.clone()),
        index,
        families,
        post_script_name,
        style,
        weight,
        stretch,
        monospaced,
    };
    Some((info, axis))
}

/// Reads the index, None when it is not of now or not whole.
pub(crate) fn from_text(text: &str) -> Option<Loaded> {
    let mut lines = text.lines();
    if lines.next()? != HEAD || lines.next()?.strip_prefix("env\t")? != env_line() {
        return None;
    }
    let mut fonts =
        Fonts { db: Database::new(), axes: Axes::new(), desktop: String::new(), known: 0 };
    let mut files = Vec::new();
    let mut whole = false;
    for line in lines {
        let (kind, rest) = line.split_once('\t')?;
        match kind {
            "watch" => {
                let (was, path) = rest.split_once('\t')?;
                if stamp(Path::new(path)) != was {
                    log::info!("font index: {path} changed, all fonts are read again");
                    return None;
                }
            }
            "file" => {
                let (was, path) = rest.split_once('\t')?;
                files.push((PathBuf::from(path), was.to_owned()));
            }
            "names" => {
                let mut names = rest.split('\t');
                fonts.db.set_serif_family(names.next()?);
                fonts.db.set_sans_serif_family(names.next()?);
                fonts.db.set_monospace_family(names.next()?);
                fonts.db.set_cursive_family(names.next()?);
                fonts.db.set_fantasy_family(names.next()?);
            }
            "desktop" => rest.clone_into(&mut fonts.desktop),
            "known" => fonts.known = rest.parse().ok()?,
            "face" => {
                let (info, axis) = face_of(rest, &files)?;
                let id = fonts.db.push_face_info(info);
                fonts.axes.insert(id, axis);
            }
            "end" => whole = rest.parse() == Ok(fonts.db.len()),
            _ => return None,
        }
    }
    (whole && !fonts.db.is_empty()).then_some(Loaded { fonts, files })
}

pub(crate) fn read(path: &Path) -> Option<Loaded> {
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    from_text(&std::fs::read_to_string(path).ok()?)
}

/// First a file next to it, then the name: a crash halfway leaves the old one.
pub(crate) fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = path.with_extension(format!("new{}", std::process::id()));
    std::fs::write(&new, text)
        .and_then(|()| std::fs::rename(&new, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&new);
        })
}

/// A font file is not the one of the index any more. Looks at all of them, so not for the
/// start.
pub(crate) fn changed(files: &[(PathBuf, Stamp)]) -> bool {
    files.iter().any(|(path, was)| stamp(path) != *was)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("font-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// two faces in one file, the second variable
    fn sample(dir: &Path) -> Fonts {
        let file = dir.join("a.ttc");
        std::fs::write(&file, b"not a real font").unwrap();
        let mut db = Database::new();
        db.set_cursive_family("Curly");
        let mut axes = Axes::new();
        for (index, style, axis) in [(0, Style::Normal, None), (1, Style::Italic, Some((100., 900.5)))] {
            let id = db.push_face_info(FaceInfo {
                id: ID::dummy(),
                source: Source::File(file.clone()),
                index,
                families: vec![
                    ("Sample Sans".into(), Language::English_UnitedStates),
                    ("Voorbeeld é".into(), Language::Unknown),
                ],
                post_script_name: format!("Sample-{index}"),
                style,
                weight: Weight(650),
                stretch: Stretch::SemiCondensed,
                monospaced: index == 1,
            });
            axes.insert(id, axis);
        }
        Fonts { db, axes, desktop: "Sample Sans".into(), known: u64::MAX }
    }

    #[test]
    fn what_goes_in_comes_out() {
        let dir = folder("round");
        let fonts = sample(&dir);
        let got = from_text(&to_text(&fonts, &[]).unwrap()).unwrap();
        assert_eq!(got.fonts.desktop, "Sample Sans");
        assert_eq!(got.fonts.known, u64::MAX);
        assert_eq!(got.fonts.db.family_name(&Family::Cursive), "Curly");
        assert_eq!(got.files.len(), 1);
        assert!(!changed(&got.files));
        for (a, b) in fonts.db.faces().zip(got.fonts.db.faces()) {
            assert_eq!(
                (a.id, a.index, &a.families, &a.post_script_name, a.style, a.weight, a.stretch, a.monospaced),
                (b.id, b.index, &b.families, &b.post_script_name, b.style, b.weight, b.stretch, b.monospaced)
            );
            assert_eq!(file_of(a), file_of(b));
            assert_eq!(fonts.axes[&a.id], got.fonts.axes[&b.id]);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_font_in_the_folder_makes_it_old() {
        let dir = folder("new");
        let text = to_text(&sample(&dir), &[]).unwrap();
        assert!(from_text(&text).is_some());
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("b.ttf"), b"x").unwrap();
        assert!(from_text(&text).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_font_overwritten_in_place_is_found_later() {
        let dir = folder("place");
        let got = from_text(&to_text(&sample(&dir), &[]).unwrap()).unwrap();
        std::fs::write(dir.join("a.ttc"), b"a other font, longer").unwrap();
        assert!(changed(&got.files));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn half_a_file_or_a_strange_one_is_no_index() {
        let dir = folder("half");
        let text = to_text(&sample(&dir), &[]).unwrap();
        // cut at every line
        for (at, _) in text.match_indices('\n').take(text.lines().count() - 1) {
            assert!(from_text(&text[..at]).is_none());
        }
        assert!(from_text("").is_none());
        assert!(from_text(&text.replace(HEAD, "kopermail font index 1")).is_none());
        assert!(from_text(&text.replace("face\t0\t", "face\t7\t")).is_none());
        assert!(from_text(&text.replace("end\t2", "end\t3")).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_name_with_a_tab_gives_no_index() {
        let dir = folder("tab");
        let mut fonts = sample(&dir);
        fonts.desktop = "a\tb".into();
        assert!(to_text(&fonts, &[]).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_number_does_not_care_about_order() {
        assert_eq!(number_of(b"/a\n/b\n"), number_of(b"/b\n/a"));
        assert_ne!(number_of(b"/a\n/b"), number_of(b"/a\n/c"));
        assert_ne!(number_of(b"/a"), number_of(b"/a\n/b"));
        assert_eq!(number_of(b"\n"), 0);
    }

    #[test]
    fn write_then_read() {
        let dir = folder("write");
        let fonts_dir = dir.join("fonts");
        std::fs::create_dir_all(&fonts_dir).unwrap();
        let text = to_text(&sample(&fonts_dir), &[]).unwrap();
        let file = dir.join("cache/fonts.idx");
        assert!(read(&file).is_none());
        write(&file, &text).unwrap();
        assert!(read(&file).is_some());
        assert_eq!(std::fs::read_dir(dir.join("cache")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
