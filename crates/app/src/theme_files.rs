// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Theme files on disk and the gallery on github. A theme is a json with colours and
//! maybe pictures. Everything from outside is checked here before it is used: the json
//! by the settings crate, a picture is decoded with limits and saved again as a new
//! png, only that png is ever shown. From github only the fixed address, https, no
//! redirects, a size limit per file and the sha256 the index gives must match.

use lang::tr;
use std::path::{Path, PathBuf};

use gpui::Context;
use outlook_core::text::hex;
use serde::Deserialize;
use settings::{ThemeArea, UserTheme};
use sha2::{Digest, Sha256};

use crate::state::Shell;

/// the gallery: the themes folder of the kopermail repository
const GALLERY: &str = "https://raw.githubusercontent.com/bschelst/kopermail/main/themes/";
const MAX_INDEX: usize = 256 * 1024;
/// base64 of a ed25519 signature is 88, a bit room for a newline
const MAX_SIG: usize = 1024;
/// The public key the gallery list is signed with (themes/sign.sh). Only a list with
/// a good signature of it is used: the sums in the list then say the files are ours
/// too. A changed list on github (stolen token, bad merge) is refused.
const GALLERY_KEY: [u8; 32] = [
    0xa4, 0xd5, 0x2b, 0x5b, 0x53, 0xcc, 0x81, 0xa6, 0xe8, 0x1f, 0xde, 0x98, 0xfe, 0x57, 0x1f, 0x01,
    0xcc, 0x32, 0xe3, 0xc7, 0x59, 0x7f, 0xcb, 0xf4, 0x04, 0x7a, 0x44, 0xe6, 0xc3, 0xef, 0x15, 0xf6,
];
const MAX_GALLERY: usize = 100;
const MAX_FILES: usize = 8;
const MAX_PICTURE_DOWNLOAD: usize = 10 * 1024 * 1024;
/// a theme picture is made at most this big (longest side), enough for a pane
const MAX_SIDE: u32 = 1600;
const MAX_DESCRIPTION: usize = 200;
/// a preview from github: the download at most, and the side of the picture we keep
const MAX_PREVIEW_DOWNLOAD: usize = 2 * 1024 * 1024;
const PREVIEW_SIDE: u32 = 640;

/// Which list the Add-ons page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddonTab {
    #[default]
    Installed,
    Gallery,
}

#[derive(Default)]
pub struct ThemesState {
    pub tab: AddonTab,
    /// checked previews per theme id (from github), the logo when there is none
    pub previews: std::collections::HashMap<String, std::sync::Arc<gpui::Image>>,
    pub installed: Vec<UserTheme>,
    /// files in the folder that are no good, with why
    pub bad: Vec<(String, String)>,
    pub gallery: Vec<GalleryTheme>,
    /// what the gallery part says: loading, failed...
    pub note: Option<String>,
    pub busy: bool,
    pub loaded: bool,
    /// installed themes where the gallery has a newer version
    pub updates: std::collections::HashSet<String>,
    /// the gallery was asked one time this run for the update check
    pub checked: bool,
    /// the previews of the gallery were fetched this run
    pub previews_asked: bool,
    /// the page of the cards, and the search text it belongs to: an other search
    /// starts on the first page again
    pub page: usize,
    pub page_search: String,
    /// how the cards are ordered, both tabs
    pub sort: crate::theme_dates::AddonSort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalleryFile {
    pub name: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalleryTheme {
    pub id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub files: Vec<GalleryFile>,
    /// a screenshot of the theme for the card
    pub preview: Option<GalleryFile>,
    /// YYYY-MM-DD from dates.json, for sorting (theme_dates.rs)
    pub released: Option<String>,
    pub updated: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIndex {
    themes: Vec<RawEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    id: String,
    name: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    files: Vec<RawFile>,
    #[serde(default)]
    preview: Option<RawFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    name: String,
    sha256: String,
}

fn sum_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn short_line(s: &str, max: usize) -> Option<String> {
    let t = s.trim();
    (t.chars().count() <= max && !t.chars().any(settings::hidden_char)).then(|| t.to_owned())
}

/// One entry of the index, or None when anything in it is off (then it is not shown).
fn gallery_entry(e: RawEntry) -> Option<GalleryTheme> {
    if settings::theme_id(&e.id).as_deref() != Some(e.id.as_str()) {
        return None;
    }
    let json = format!("{}.json", e.id);
    let files: Vec<GalleryFile> = e
        .files
        .into_iter()
        .map(|f| GalleryFile { name: f.name, sha256: f.sha256.to_ascii_lowercase() })
        .collect();
    let names_ok = files.iter().all(|f| f.name == json || settings::image_name_ok(&f.name));
    let sums_ok = files.iter().all(|f| sum_ok(&f.sha256));
    // a bad preview only loses the preview, the theme stays
    let preview = e
        .preview
        .map(|f| GalleryFile { name: f.name, sha256: f.sha256.to_ascii_lowercase() })
        .filter(|f| settings::image_name_ok(&f.name) && sum_ok(&f.sha256));
    let one_json = files.iter().filter(|f| f.name == json).count() == 1;
    let unique = files
        .iter()
        .map(|f| f.name.to_ascii_lowercase())
        .collect::<std::collections::HashSet<_>>()
        .len()
        == files.len();
    if !(names_ok && sums_ok && one_json && unique && files.len() <= MAX_FILES) {
        return None;
    }
    Some(GalleryTheme {
        name: short_line(&e.name, 40).filter(|n| !n.is_empty())?,
        author: short_line(&e.author, 60)?,
        description: short_line(&e.description, MAX_DESCRIPTION)?,
        id: e.id,
        files,
        preview,
        released: None,
        updated: None,
    })
}

/// The list is from us: the signature (base64 in index.json.sig) over the exact bytes.
pub(crate) fn signed_by_us(index: &[u8], sig_text: &[u8]) -> Result<(), String> {
    use base64::Engine as _;
    use ed25519_dalek::{Signature, VerifyingKey};
    let bad = || tr!("the theme list is not signed by Kopermail, it is not used").to_owned();
    let text = std::str::from_utf8(sig_text).map_err(|_| bad())?.trim();
    let raw = base64::engine::general_purpose::STANDARD.decode(text).map_err(|_| bad())?;
    let sig = Signature::try_from(raw.as_slice()).map_err(|_| bad())?;
    let key = VerifyingKey::from_bytes(&GALLERY_KEY).map_err(|_| bad())?;
    key.verify_strict(index, &sig).map_err(|_| bad())
}

/// The list from github, only when the signature is good.
async fn fetch_index() -> Result<Vec<GalleryTheme>, String> {
    let index = download("index.json", MAX_INDEX).await?;
    let sig = download("index.json.sig", MAX_SIG).await?;
    signed_by_us(&index, &sig)?;
    let list = parse_index(&index)?;
    // the dates are extra: without them the list is still good
    let dates = crate::theme_dates::fetch_dates().await;
    Ok(crate::theme_dates::with_dates(list, &dates))
}

/// The index of the gallery: the good entries, the rest is left out.
pub(crate) fn parse_index(bytes: &[u8]) -> Result<Vec<GalleryTheme>, String> {
    let raw: RawIndex = serde_json::from_slice(bytes).map_err(|e| tr!("the theme list is not valid: {e}", e = e))?;
    let mut seen = std::collections::HashSet::new();
    // the same id two times: only the first, two cards for one theme confuse
    Ok(raw
        .themes
        .into_iter()
        .take(MAX_GALLERY)
        .filter_map(gallery_entry)
        .filter(|t| seen.insert(t.id.clone()))
        .collect())
}

pub(crate) async fn download(name: &str, max: usize) -> Result<Vec<u8>, String> {
    let client = netproxy::apply(reqwest::Client::builder())
        .timeout(std::time::Duration::from_secs(60))
        .https_only(true)
        // only the fixed address, a redirect could lead anywhere
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Kopermail/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client
        .get(format!("{GALLERY}{name}"))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(tr!("Kopermail said {status}", status = resp.status()));
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if out.len() + chunk.len() > max {
            return Err(tr!("{name} is too big", name = name));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// A file of one theme: in its own folder (themes/<id>/), the flat place of the
/// gallery before 0.4.112 as fallback. The id is a clean name, parse_index checked it.
async fn download_of(id: &str, name: &str, max: usize) -> Result<Vec<u8>, String> {
    match download(&format!("{id}/{name}"), max).await {
        Ok(b) => Ok(b),
        Err(e) => download(name, max).await.map_err(|_| e),
    }
}

/// All files of one gallery theme, each checked on its sha256 from the index.
async fn download_theme(t: GalleryTheme) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    for f in &t.files {
        let max = if f.name.ends_with(".json") {
            settings::MAX_THEME_BYTES as usize
        } else {
            MAX_PICTURE_DOWNLOAD
        };
        let bytes = download_of(&t.id, &f.name, max).await?;
        if hex(&Sha256::digest(&bytes)) != f.sha256 {
            return Err(tr!("{name} is not the file the list names (checksum differs)", name = f.name));
        }
        out.push((f.name.clone(), bytes));
    }
    Ok(out)
}

/// The previews of the gallery are a cache: <themes>/.gallery/<id>.png
fn preview_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(settings::GALLERY_CACHE).join(format!("{id}.png"))
}

/// What a theme from the gallery was at the install: its files with there sums.
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    files: Vec<SourceFile>,
}

#[derive(serde::Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct SourceFile {
    name: String,
    sha256: String,
}

fn source_of(t: &GalleryTheme) -> Vec<SourceFile> {
    let mut v: Vec<SourceFile> = t
        .files
        .iter()
        .map(|f| SourceFile { name: f.name.clone(), sha256: f.sha256.clone() })
        .collect();
    v.sort();
    v
}

/// Kept next to the theme after an install from the gallery.
fn write_source(dir: &Path, t: &GalleryTheme) -> Result<(), String> {
    let folder = settings::make_theme_folder(dir, &t.id)?;
    let text = serde_json::to_string_pretty(&Source { files: source_of(t) }).map_err(|e| e.to_string())?;
    let out = folder.join(settings::SOURCE_FILE);
    let part = folder.join(".source.json.part");
    let _ = std::fs::remove_file(&part);
    std::fs::write(&part, text).map_err(|e| e.to_string())?;
    std::fs::rename(&part, out).map_err(|e| e.to_string())
}

/// The files the installed theme had in the gallery, None: not from the gallery.
fn read_source(dir: &Path, id: &str) -> Option<Vec<SourceFile>> {
    let path = settings::theme_folder(dir, id)?.join(settings::SOURCE_FILE);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 {
        return None;
    }
    let mut files = serde_json::from_slice::<Source>(&std::fs::read(&path).ok()?).ok()?.files;
    files.sort();
    Some(files)
}

/// The installed themes that came from the gallery and are different there now.
fn themes_to_update(dir: &Path, installed: &[UserTheme], gallery: &[GalleryTheme]) -> std::collections::HashSet<String> {
    installed
        .iter()
        .filter_map(|t| {
            let g = gallery.iter().find(|g| g.id == t.id)?;
            let had = read_source(dir, &t.id)?;
            (had != source_of(g)).then(|| t.id.clone())
        })
        .collect()
}

/// A preview from github made safe like a theme picture: checked, small, a new png.
fn make_preview(bytes: &[u8], out: &Path) -> Result<(), String> {
    let tmp = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    std::fs::write(tmp.path(), bytes).map_err(|e| e.to_string())?;
    let img = crate::state::decode_theme_picture(tmp.path()).map_err(|e| format!("{e}"))?;
    let img = img.resize(PREVIEW_SIDE, PREVIEW_SIDE, image::imageops::FilterType::Lanczos3);
    if let Some(d) = out.parent() {
        // the cache folder must be a real folder, a link could put the png anywhere
        if std::fs::symlink_metadata(d).is_ok_and(|m| !m.is_dir()) {
            return Err(tr!("the preview folder is no folder").into());
        }
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = out.with_extension("part");
    // nothing old (or a planted link) where the png is written
    let _ = std::fs::remove_file(&part);
    if let Err(e) = img.save_with_format(&part, image::ImageFormat::Png) {
        let _ = std::fs::remove_file(&part);
        return Err(e.to_string());
    }
    std::fs::rename(&part, out).map_err(|e| e.to_string())
}

/// The previews of the gallery: downloaded, sha256 checked, made safe and kept. A
/// preview that fails is left out (the card shows the logo), the rest goes on.
async fn fetch_previews(list: Vec<GalleryTheme>, dir: PathBuf) -> Vec<String> {
    let mut done = Vec::new();
    for t in list {
        let Some(p) = t.preview else { continue };
        // the cache is there allready: no download again (an update takes it away)
        if std::fs::symlink_metadata(preview_path(&dir, &t.id)).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Ok(bytes) = download_of(&t.id, &p.name, MAX_PREVIEW_DOWNLOAD).await else { continue };
        if hex(&Sha256::digest(&bytes)) != p.sha256 {
            tracing::warn!("theme preview {} skipped: checksum differs", p.name);
            continue;
        }
        let out = preview_path(&dir, &t.id);
        let made = tokio::task::spawn_blocking(move || make_preview(&bytes, &out)).await;
        match made {
            Ok(Ok(())) => done.push(t.id),
            Ok(Err(e)) => tracing::warn!("theme preview {} skipped: {e}", p.name),
            Err(e) => tracing::warn!("theme preview {} skipped: {e}", p.name),
        }
    }
    done
}

/// A theme picture made safe: decoded with limits, at most MAX_SIDE, a new png.
fn prepare_picture(src: &Path, out: &Path) -> Result<(), String> {
    let img = crate::state::decode_theme_picture(src).map_err(|e| e.to_string())?;
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    // nothing old (or a planted link) where the new png comes
    let _ = std::fs::remove_file(out);
    let saved = img.save_with_format(out, image::ImageFormat::Png).map_err(|e| e.to_string());
    if saved.is_err() {
        let _ = std::fs::remove_file(out);
    }
    saved
}

fn read_theme_text(src: &Path) -> Result<String, String> {
    let meta = std::fs::symlink_metadata(src).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > settings::MAX_THEME_BYTES {
        return Err(tr!("not a theme file (no plain file, or too big)").into());
    }
    std::fs::read_to_string(src).map_err(|e| e.to_string())
}

/// A theme json (with its pictures next to it) into the themes folder. All is checked
/// before anything is kept: the json first, then every picture into a new png. When
/// one picture is no good the theme is not installed at all.
pub(crate) fn install_theme_file(src: &Path, dir: &Path) -> Result<UserTheme, String> {
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let id = settings::theme_id(&stem).unwrap_or_else(|| "theme".into());
    // read one time: the checked text is the text that is kept
    let text = read_theme_text(src)?;
    let theme = settings::parse_theme(&id, &text)?;
    let from = src.parent().ok_or(tr!("the theme file has no folder"))?;
    let fresh = settings::theme_folder(dir, &id).is_some_and(|f| std::fs::symlink_metadata(f).is_err());
    let folder = settings::make_theme_folder(dir, &id)?;
    // a new folder that ends up without a theme goes away again
    let drop_fresh = || {
        if fresh {
            let _ = std::fs::remove_dir_all(&folder);
        }
    };
    let mut made: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut fail = None;
    for a in ThemeArea::ALL {
        let Some(name) = theme.area(a).image.clone() else { continue };
        let part = folder.join(format!(".{}.part", theme.image_file(a)));
        match prepare_picture(&from.join(&name), &part) {
            Ok(()) => made.push((part, folder.join(theme.image_file(a)))),
            Err(e) => {
                fail = Some(tr!("the picture {name} can not be used: {e}", name = name, e = e));
                break;
            }
        }
    }
    if let Some(e) = fail {
        for (part, _) in &made {
            let _ = std::fs::remove_file(part);
        }
        drop_fresh();
        return Err(e);
    }
    // the pictures first, then the json: a theme is never there without its pictures.
    // The pictures of a older version wait as .old, so a failed json write puts them
    // back and that version stays whole
    let mut kept: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (_, done) in &made {
        let old = done.with_extension("png.old");
        let _ = std::fs::remove_file(&old);
        if std::fs::symlink_metadata(done).is_ok() && std::fs::rename(done, &old).is_ok() {
            kept.push((old, done.clone()));
        }
    }
    let undo = |made: &[(PathBuf, PathBuf)], kept: &[(PathBuf, PathBuf)]| {
        for (part, done) in made {
            let _ = std::fs::remove_file(part);
            let _ = std::fs::remove_file(done);
        }
        for (old, done) in kept {
            // a failed restore must be seen, the old theme is half gone then
            if let Err(e) = std::fs::rename(old, done) {
                tracing::warn!("theme file {} not put back: {e}", done.display());
            }
        }
    };
    for (part, done) in &made {
        if let Err(e) = std::fs::rename(part, done) {
            undo(&made, &kept);
            drop_fresh();
            return Err(e.to_string());
        }
    }
    let theme = match settings::store_theme(&id, &text, dir) {
        Ok(t) => t,
        Err(e) => {
            undo(&made, &kept);
            drop_fresh();
            return Err(e);
        }
    };
    for (old, _) in &kept {
        let _ = std::fs::remove_file(old);
    }
    // a picture of an older version of this theme that the new one no longer has
    for a in ThemeArea::ALL {
        if theme.area(a).image.is_none() {
            let _ = std::fs::remove_file(folder.join(theme.image_file(a)));
        }
    }
    // the note of the gallery goes: this is a other theme now (a file of the user).
    // An install from the gallery writes it again after this
    let _ = std::fs::remove_file(folder.join(settings::SOURCE_FILE));
    Ok(theme)
}

/// The own folder of the theme away, with all in it. Only a real folder: a link
/// with that name is taken away itself, never what it points to.
fn remove_theme_files(dir: &Path, id: &str) -> Result<(), String> {
    let folder = settings::theme_folder(dir, id).ok_or(tr!("not a theme name"))?;
    let meta = std::fs::symlink_metadata(&folder).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        std::fs::remove_dir_all(&folder).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(&folder).map_err(|e| e.to_string())
    }
}

impl Shell {
    /// The themes folder read again (the Appearance page opens, after a change).
    pub(crate) fn reload_themes(&mut self, cx: &mut Context<Self>) {
        let Ok(dir) = settings::themes_dir() else { return };
        let (ok, bad) = settings::load_themes(&dir);
        self.themes.installed = ok;
        self.themes.bad = bad;
        self.themes.loaded = true;
        self.load_previews(&dir, cx);
        self.themes.updates = themes_to_update(&dir, &self.themes.installed, &self.themes.gallery);
    }

    /// The Add-ons page opens: one time per run the gallery list is fetched when a
    /// theme came from there, so its card can say there is an update.
    pub(crate) fn check_theme_updates(&mut self, cx: &mut Context<Self>) {
        if self.themes.checked || self.themes.busy || !self.themes.gallery.is_empty() {
            return;
        }
        let Ok(dir) = settings::themes_dir() else { return };
        if !self.themes.installed.iter().any(|t| read_source(&dir, &t.id).is_some()) {
            return;
        }
        self.themes.checked = true;
        if self.demo {
            self.load_theme_gallery(cx);
            return;
        }
        // only the list (one small file), no pictures: the previews come when the
        // gallery tab is opened
        let job = self.rt.spawn(fetch_index());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(list)) = job.await else { return };
            let _ = this.update(cx, |s, cx| {
                if s.themes.gallery.is_empty() {
                    s.themes.gallery = list;
                }
                s.themes.updates = themes_to_update(&dir, &s.themes.installed, &s.themes.gallery);
                cx.notify();
            });
        })
        .detach();
    }

    /// The kept previews of the installed and the gallery themes, checked as png.
    /// Reading and decoding (up to 12 MB a file) is done in the back, not on the ui thread.
    fn load_previews(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .themes
            .installed
            .iter()
            .map(|t| t.id.clone())
            .chain(self.themes.gallery.iter().map(|t| t.id.clone()))
            .collect();
        let dir = dir.to_path_buf();
        let job = cx.background_executor().spawn(async move {
            ids.into_iter()
                .filter_map(|id| crate::theme::theme_png(&preview_path(&dir, &id)).map(|img| (id, img)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            let _ = this.update(cx, |s, cx| {
                s.themes.previews.extend(found);
                cx.notify();
            });
        })
        .detach();
    }

    /// None: the normal look again.
    pub(crate) fn choose_theme(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        // the file can be new (just installed), so read it again
        crate::theme::forget_user_theme(cx);
        let same = self.settings.appearance.theme == id;
        self.update_settings(|s| s.appearance.theme = id, cx);
        // the same theme again (a new version of it): the settings do not change, so
        // update_settings did not apply, do it by hand
        if same {
            crate::theme::apply(&self.settings.appearance, self.system_appearance, cx);
        }
        cx.notify();
    }

    pub(crate) fn open_themes_folder(&mut self, cx: &mut Context<Self>) {
        match settings::themes_dir() {
            Ok(dir) => {
                let _ = std::fs::create_dir_all(&dir);
                cx.open_with_system(&dir);
            }
            Err(e) => self.notice = Some(tr!("No themes folder: {e}", e = e)),
        }
    }

    pub(crate) fn remove_theme(&mut self, id: String, cx: &mut Context<Self>) {
        let Ok(dir) = settings::themes_dir() else { return };
        if let Err(e) = remove_theme_files(&dir, &id) {
            self.notice = Some(tr!("The theme could not be removed: {e}", e = e));
        }
        if self.settings.appearance.theme.as_deref() == Some(id.as_str()) {
            self.choose_theme(None, cx);
        }
        self.reload_themes(cx);
        cx.notify();
    }

    /// "Add theme file...": a json of the user, its pictures next to it.
    pub(crate) fn add_theme_file(&mut self, cx: &mut Context<Self>) {
        let Ok(dir) = settings::themes_dir() else { return };
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Add theme").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(src) = paths.into_iter().next() else { return };
            // one install at a time: two of the same id ran over the same tmp files
            let free = this.update(cx, |s, cx| {
                let free = !s.themes.busy;
                if free {
                    s.themes.busy = true;
                    s.themes.note = Some(tr!("Installing the theme...").into());
                    cx.notify();
                }
                free
            });
            if !matches!(free, Ok(true)) {
                return;
            }
            let made = cx
                .background_executor()
                .spawn(async move { install_theme_file(&src, &dir) })
                .await;
            let _ = this.update(cx, |s, cx| s.theme_installed(made, cx));
        })
        .detach();
    }

    fn theme_installed(&mut self, made: Result<UserTheme, String>, cx: &mut Context<Self>) {
        self.themes.busy = false;
        match made {
            Ok(t) => {
                let update = self.themes.updates.contains(&t.id);
                let in_use = self.settings.appearance.theme.as_deref() == Some(t.id.as_str());
                let before = self.themes.installed.iter().find(|i| i.id == t.id).map(|i| (i.name.clone(), i.author.clone()));
                self.themes.note = Some(match before {
                    // an update that changes who it is: the user should see that
                    Some((name, author)) if update && (name != t.name || author != t.author) => tr!(
                        "Theme {name} updated. It is now called {new_name} by {author}.", name = name, new_name = t.name, author = t.author.as_deref().unwrap_or(tr!("no one"))),
                    _ if update => tr!("Theme {name} updated", name = t.name),
                    _ => tr!("Theme {name} installed", name = t.name),
                });
                self.reload_themes(cx);
                // an update leaves the choice of theme alone, the one in use is drawn new
                if !update || in_use {
                    self.choose_theme(Some(t.id), cx);
                }
            }
            Err(e) => self.themes.note = Some(tr!("That theme can not be used: {e}", e = e)),
        }
        cx.notify();
    }

    /// The list of themes on github, on a click (no traffic on its own).
    pub(crate) fn load_theme_gallery(&mut self, cx: &mut Context<Self>) {
        if self.themes.busy {
            return;
        }
        if self.demo {
            // nothing goes out to the internet: the gallery as it is in the repo
            let list = parse_index(include_bytes!("../../../themes/index.json")).unwrap_or_default();
            let dates = crate::theme_dates::parse_dates(include_bytes!("../../../themes/dates.json"));
            self.themes.gallery = crate::theme_dates::with_dates(list, &dates);
            self.themes.note = Some(tr!("Demo mode: the gallery of this build, not fetched from Kopermail.").into());
            if let Ok(dir) = settings::themes_dir() {
                self.load_previews(&dir, cx);
                self.themes.updates = themes_to_update(&dir, &self.themes.installed, &self.themes.gallery);
            }
            return;
        }
        self.themes.busy = true;
        self.themes.note = Some(tr!("Getting the themes from Kopermail...").into());
        let job = self.rt.spawn(fetch_index());
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                s.themes.busy = false;
                match out {
                    Ok(list) => {
                        s.themes.note = list.is_empty().then(|| tr!("No themes from Kopermail yet").into());
                        s.themes.gallery = list.clone();
                        if let Ok(dir) = settings::themes_dir() {
                            s.themes.updates = themes_to_update(&dir, &s.themes.installed, &list);
                        }
                        s.fetch_theme_previews(list, cx);
                    }
                    Err(e) => s.themes.note = Some(tr!("The themes could not be fetched: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The screenshots of the gallery behind the list, the logo stays until they come.
    pub(crate) fn fetch_theme_previews(&mut self, list: Vec<GalleryTheme>, cx: &mut Context<Self>) {
        let Ok(dir) = settings::themes_dir() else { return };
        self.themes.previews_asked = true;
        let job = self.rt.spawn(fetch_previews(list, dir.clone()));
        cx.spawn(async move |this, cx| {
            if job.await.is_ok_and(|done| !done.is_empty()) {
                let _ = this.update(cx, |s, cx| {
                    s.load_previews(&dir, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn install_gallery_theme(&mut self, t: GalleryTheme, cx: &mut Context<Self>) {
        let Ok(dir) = settings::themes_dir() else { return };
        if self.themes.busy {
            return;
        }
        if self.demo {
            self.themes.note = Some(tr!("Demo mode does not install from Kopermail.").into());
            return;
        }
        self.themes.busy = true;
        self.themes.note = Some(tr!("Getting {name}...", name = t.name));
        let id = t.id.clone();
        let job = self.rt.spawn(async move {
            let files = download_theme(t.clone()).await?;
            // the disk and the pictures are blocking work
            tokio::task::spawn_blocking(move || -> Result<UserTheme, String> {
                let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
                for (name, bytes) in &files {
                    std::fs::write(tmp.path().join(name), bytes).map_err(|e| e.to_string())?;
                }
                let theme = install_theme_file(&tmp.path().join(format!("{id}.json")), &dir)?;
                // for the update check later, and a new preview with the next look
                if let Err(e) = write_source(&dir, &t) {
                    tracing::warn!("theme {id}: no source.json, no update check for it: {e}");
                }
                let _ = std::fs::remove_file(preview_path(&dir, &id));
                Ok(theme)
            })
            .await
            .map_err(|e| e.to_string())?
        });
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| s.theme_installed(out, cx));
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUM: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    /// the gallery in the repo itself: every entry kept, every sum right, every theme
    /// readable. Else the app on GitHub shows less (or nothing) and nobody sees why
    #[test]
    fn the_gallery_in_the_repo_is_good() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        let bytes = std::fs::read(dir.join("index.json")).unwrap();
        // signed after the last change (themes/sign.sh), else the app refuses the list
        let sig = std::fs::read(dir.join("index.json.sig")).unwrap();
        signed_by_us(&bytes, &sig).expect("run themes/sign.sh after changing index.json");
        let mut changed = bytes.clone();
        changed.extend_from_slice(b" ");
        assert!(signed_by_us(&changed, &sig).is_err(), "one byte more must break it");
        assert!(signed_by_us(&bytes, b"not base64!").is_err());
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let list = parse_index(&bytes).unwrap();
        assert_eq!(list.len(), raw["themes"].as_array().unwrap().len(), "an entry was dropped");
        for t in &list {
            assert!(t.preview.is_some(), "{} has no good preview", t.id);
            for f in t.files.iter().chain(t.preview.iter()) {
                // every theme in its own folder, the app gets it from there
                let data = std::fs::read(dir.join(&t.id).join(&f.name)).unwrap();
                assert_eq!(hex(&Sha256::digest(&data)), f.sha256, "{}", f.name);
            }
            let text = std::fs::read_to_string(dir.join(&t.id).join(format!("{}.json", t.id))).unwrap();
            let theme = settings::parse_theme(&t.id, &text).unwrap();
            for a in ThemeArea::ALL {
                if let Some(name) = &theme.area(a).image {
                    assert!(t.files.iter().any(|f| &f.name == name), "{name} is not in the index");
                }
            }
        }
    }

    fn index(files: &str) -> String {
        format!(r#"{{"themes":[{{"id":"harbour","name":"Harbour","author":"me","description":"calm","files":[{files}]}}]}}"#)
    }

    #[test]
    fn a_good_index_entry() {
        let files = format!(r#"{{"name":"harbour.json","sha256":"{SUM}"}},{{"name":"sea.jpg","sha256":"{SUM}"}}"#);
        let list = parse_index(index(&files).as_bytes()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].files.len(), 2);
    }

    #[test]
    fn entries_with_tricks_are_left_out() {
        for files in [
            // a path in a file name
            format!(r#"{{"name":"harbour.json","sha256":"{SUM}"}},{{"name":"../x.png","sha256":"{SUM}"}}"#),
            // no json of the theme self
            format!(r#"{{"name":"sea.jpg","sha256":"{SUM}"}}"#),
            // a short checksum
            r#"{"name":"harbour.json","sha256":"abc"}"#.to_owned(),
            // the same file twice
            format!(r#"{{"name":"harbour.json","sha256":"{SUM}"}},{{"name":"harbour.json","sha256":"{SUM}"}}"#),
            // something that is no picture
            format!(r#"{{"name":"harbour.json","sha256":"{SUM}"}},{{"name":"run.exe","sha256":"{SUM}"}}"#),
            // the same name in other case: one file on a windows or mac disk
            format!(r#"{{"name":"harbour.json","sha256":"{SUM}"}},{{"name":"Sea.png","sha256":"{SUM}"}},{{"name":"sea.png","sha256":"{SUM}"}}"#),
        ] {
            assert!(parse_index(index(&files).as_bytes()).unwrap().is_empty(), "{files}");
        }
        assert!(parse_index(b"not json").is_err());
        // one id two times: one card
        let files = format!(r#"{{"name":"harbour.json","sha256":"{SUM}"}}"#);
        let one = index(&files);
        let entry = &one[r#"{"themes":["#.len()..one.len() - 2];
        let two = format!(r#"{{"themes":[{entry},{entry}]}}"#);
        assert_eq!(parse_index(two.as_bytes()).unwrap().len(), 1, "{two}");
    }

    const THEME: &str = r##"{"name":"Harbour","base":"dark","colors":{"background":"#1f2430","surface":"#262c3a","border":"#3a4256","text":"#e6e9ef","muted":"#a7adba","accent":"#5fb3b3"},"areas":{"folders":{"image":"sea.png","veil":0.7}}}"##;

    #[test]
    fn a_theme_with_a_picture_gets_a_new_png() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        std::fs::write(from.path().join("harbour.json"), THEME).unwrap();
        image::RgbaImage::new(3000, 20).save(from.path().join("sea.png")).unwrap();
        let t = install_theme_file(&from.path().join("harbour.json"), to.path()).unwrap();
        let png = to.path().join("harbour").join(t.image_file(ThemeArea::Folders));
        let made = image::open(&png).unwrap();
        // made smaller, and a png the app wrote itself
        assert_eq!(made.width(), MAX_SIDE);
        assert!(to.path().join("harbour").join(settings::THEME_FILE).is_file());
        remove_theme_files(to.path(), "harbour").unwrap();
        assert!(!to.path().join("harbour").exists());
    }

    #[test]
    fn a_theme_from_the_gallery_knows_when_there_is_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let from = tempfile::tempdir().unwrap();
        std::fs::write(from.path().join("harbour.json"), THEME).unwrap();
        image::RgbaImage::new(20, 20).save(from.path().join("sea.png")).unwrap();
        let t = install_theme_file(&from.path().join("harbour.json"), dir.path()).unwrap();
        let file = |name: &str, sha256: &str| GalleryFile { name: name.into(), sha256: sha256.into() };
        let g = GalleryTheme {
            id: "harbour".into(),
            name: "Harbour".into(),
            author: String::new(),
            description: String::new(),
            files: vec![file("harbour.json", SUM), file("sea.png", SUM)],
            preview: None,
            released: None,
            updated: None,
        };
        let installed = vec![t];
        // a theme from a file has no source: never an update
        assert!(themes_to_update(dir.path(), &installed, std::slice::from_ref(&g)).is_empty());
        write_source(dir.path(), &g).unwrap();
        assert!(themes_to_update(dir.path(), &installed, std::slice::from_ref(&g)).is_empty());
        let newer = GalleryTheme { files: vec![file("harbour.json", &"b".repeat(64)), file("sea.png", SUM)], ..g };
        assert!(themes_to_update(dir.path(), &installed, &[newer]).contains("harbour"));
    }

    #[test]
    fn a_fake_picture_stops_the_whole_theme() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        std::fs::write(from.path().join("harbour.json"), THEME).unwrap();
        std::fs::write(from.path().join("sea.png"), b"<svg onload=alert(1)>").unwrap();
        assert!(install_theme_file(&from.path().join("harbour.json"), to.path()).is_err());
        // nothing kept: no json, no picture, no half file
        assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 0);
    }
}
