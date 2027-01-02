// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Spelling, like Editor in outlook: hunspell dictionaries (the ones libreoffice and
//! firefox use too, of the system or downloaded in the app), checked in pure rust. A word is right when one of
//! the loaded languages knows it. Loaded once in the background at start.

use lang::tr;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use spellbook::Dictionary;

/// a dictionary file bigger than this is no dictionary
pub(crate) const MAX_DIC_BYTES: u64 = 30 * 1024 * 1024;
const MAX_WORD: usize = 60;
/// paragraphs whose result is kept, so a long mail is not checked every frame
const MAX_CACHED: usize = 2000;

/// wrong words per paragraph
type Paragraphs = HashMap<String, Vec<Range<usize>>>;

pub struct Spell {
    dicts: Vec<(String, Dictionary)>,
    /// words the user added (Add to dictionary)
    own: RwLock<std::collections::HashSet<String>>,
    /// per language ("" is all of them), then per paragraph
    cache: RwLock<HashMap<String, Paragraphs>>,
}

/// loaded again after a dictionary was downloaded, so not a OnceLock
static SPELL: RwLock<Option<Arc<Spell>>> = RwLock::new(None);
/// words added since the last save into the settings
static LEARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// "Add to dictionary": known at once, saved in the settings at the next tick.
pub fn add_own(word: &str) {
    if let Some(s) = get() {
        s.learn(word);
    }
    if let Ok(mut l) = LEARNED.lock() {
        l.push(word.to_lowercase());
    }
}

/// The words added since the last call, for the settings file.
pub fn take_learned() -> Vec<String> {
    LEARNED
        .lock()
        .map(|mut l| std::mem::take(&mut *l))
        .unwrap_or_default()
}

/// The checker, once it is loaded (None the first moment after start, or when the
/// system has no dictionaries).
pub fn get() -> Option<Arc<Spell>> {
    if !ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    SPELL.read().ok().and_then(|s| s.clone())
}

/// on/off from the setting; the dictionaries stay loaded once they are
static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn spelling on (loading the dictionaries the first time) or off.
pub fn set_enabled(on: bool, langs: Vec<String>, own: Vec<String>) {
    ENABLED.store(on, std::sync::atomic::Ordering::Relaxed);
    if on && SPELL.read().ok().is_none_or(|s| s.is_none()) {
        start(langs, own);
    }
}

/// The folder of the app for dictionaries, where downloads go.
pub fn own_dir() -> Option<PathBuf> {
    settings::data_dir().ok().map(|p| p.join("dictionaries"))
}

/// A language has a dictionary somewhere (own folder or the system).
pub fn installed(lang: &str) -> bool {
    dirs()
        .iter()
        .any(|d| d.join(format!("{lang}.aff")).is_file() && d.join(format!("{lang}.dic")).is_file())
}

/// A dictionary in the own folder of the app (so one that can be removed again).
pub fn own_installed(lang: &str) -> bool {
    safe_code(lang)
        && own_dir().is_some_and(|d| {
            d.join(format!("{lang}.aff")).is_file() && d.join(format!("{lang}.dic")).is_file()
        })
}

/// Remove a downloaded dictionary, the system ones are not ours to touch.
pub fn remove_own(lang: &str) -> Result<(), String> {
    if !safe_code(lang) {
        return Err(tr!("not a dictionary name").into());
    }
    let dir = own_dir().ok_or(tr!("no folder for dictionaries"))?;
    for ext in ["aff", "dic"] {
        let f = dir.join(format!("{lang}.{ext}"));
        if f.is_file() {
            std::fs::remove_file(&f).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn safe_code(lang: &str) -> bool {
    !lang.is_empty()
        && lang.len() <= 32
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The languages in the own folder (downloaded or put there).
fn own_languages() -> Vec<String> {
    let Some(dir) = own_dir() else {
        return Vec::new();
    };
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = read
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".dic").map(str::to_owned)
        })
        .filter(|l| installed(l))
        .collect();
    out.sort();
    out
}

fn dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    // own folder of the app, on every system (windows has no system dictionaries,
    // there the .dic/.aff files go in here)
    if let Ok(p) = settings::data_dir() {
        out.push(p.join("dictionaries"));
    }
    if cfg!(target_os = "linux") {
        out.extend([
            PathBuf::from("/usr/share/hunspell"),
            PathBuf::from("/usr/share/myspell/dicts"),
            PathBuf::from("/usr/share/myspell"),
        ]);
        if let Some(home) = std::env::var_os("HOME") {
            out.push(PathBuf::from(home).join(".local/share/hunspell"));
        }
    }
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from("/Library/Spelling"));
        if let Some(home) = std::env::var_os("HOME") {
            out.push(PathBuf::from(home).join("Library/Spelling"));
        }
    }
    out
}

fn read(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_DIC_BYTES {
        return None;
    }
    // some dictionaries are latin-1, a lossy read still gives most words
    Some(String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned())
}

fn load_one(lang: &str) -> Option<Dictionary> {
    if !safe_code(lang) {
        return None;
    }
    dirs().into_iter().find_map(|d| {
        let aff = read(&d.join(format!("{lang}.aff")))?;
        let dic = read(&d.join(format!("{lang}.dic")))?;
        match Dictionary::new(&aff, &dic) {
            Ok(dict) => Some(dict),
            Err(e) => {
                tracing::debug!("dictionary {lang}: {e}");
                None
            }
        }
    })
}

/// The languages to load: the ones asked, else the system language and english. The
/// dictionaries the user got into the own folder always come along.
pub fn wanted(asked: &[String]) -> Vec<String> {
    let mut out = if asked.is_empty() {
        defaults()
    } else {
        asked.to_vec()
    };
    for l in own_languages() {
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

fn defaults() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(lang) = std::env::var("LANG") {
        let code = lang.split(['.', '@']).next().unwrap_or_default().to_owned();
        if code.len() >= 2 && code != "C" && code != "POSIX" {
            out.push(code);
        }
    }
    for l in ["en_US", "en_GB"] {
        if !out.iter().any(|o| o == l) {
            out.push(l.to_owned());
        }
    }
    out
}

/// Load again (after a download): the new language checks from the next frame.
pub fn reload(langs: Vec<String>, own: Vec<String>) {
    if ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        start(langs, own);
    }
}

/// Load in the background, the editor shows lines from the moment it is there.
pub fn start(langs: Vec<String>, own: Vec<String>) {
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        let dicts: Vec<(String, Dictionary)> = langs
            .into_iter()
            .filter_map(|l| load_one(&l).map(|d| (l, d)))
            .collect();
        if dicts.is_empty() {
            tracing::info!(
                "spelling: no dictionaries found (get one in Settings > Compose & reply, or put .dic/.aff files in {})",
                dirs()
                    .first()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            );
            return;
        }
        let names: Vec<&str> = dicts.iter().map(|(l, _)| l.as_str()).collect();
        tracing::info!(
            "spelling: {} loaded in {} ms",
            names.join(", "),
            t.elapsed().as_millis()
        );
        let spell = Arc::new(Spell {
            dicts,
            own: RwLock::new(own.into_iter().map(|w| w.to_lowercase()).collect()),
            cache: RwLock::new(HashMap::new()),
        });
        if let Ok(mut slot) = SPELL.write() {
            *slot = Some(spell);
        }
    });
}

/// Words that are no words to check: numbers, codes, addresses, acronyms.
fn skip(word: &str) -> bool {
    word.chars().count() < 2
        || word.len() > MAX_WORD
        // chinese and japanese have no spaces, a hole sentence would be one wrong word
        || word.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}'))
        || word
            .chars()
            .any(|c| c.is_ascii_digit() || c == '@' || c == '/' || c == '_')
        || (word
            .chars()
            .filter(|c| c.is_alphabetic())
            .all(char::is_uppercase))
        // CamelCase and mixedCase are names of things ("VNet", "NetworkAcls...")
        || word.chars().skip(1).any(char::is_uppercase)
}

/// The word sits in a token like a name in code: "max_size", "v2.beta", "Foo.Bar",
/// "build-42-x". Those got red lines in quoted error texts.
fn in_identifier(text: &str, r: &Range<usize>) -> bool {
    let stop = |c: char| c.is_whitespace() || "<>;,()\"'[]{}:".contains(c);
    let start = text.get(..r.start).and_then(|t| t.rfind(stop).map(|i| i + 1)).unwrap_or(0);
    let end = text.get(r.end..).and_then(|t| t.find(stop).map(|i| r.end + i)).unwrap_or(text.len());
    let token = text.get(start..end).unwrap_or_default().trim_end_matches(['.', '!', '?']);
    let inner_dot = token.trim_start_matches('.').contains('.');
    token.contains('_') || inner_dot || token.matches('-').count() >= 2 || token.chars().any(|c| c.is_ascii_digit())
}

/// lines that start the quoted original under a reply: everything from there down is
/// the other person's text, not checked
const QUOTE_SEPARATORS: &[&str] = &[
    "-----Original Message",
    "-----Oorspronkelijk bericht",
    "-----Ursprüngliche Nachricht",
    "-----Mensaje original",
    "-----Mensagem original",
    "-----邮件原件",
    "------------------ 原始邮件",
    "-----Messaggio originale",
    "-----Wiadomość oryginalna",
    "-----Исходное сообщение",
    "-----Оригінальне повідомлення",
    "-----Původní zpráva",
    "-----Ursprungligt meddelande",
    "-----Oprindelig meddelelse",
    "-----Opprinnelig melding",
    "-----Özgün İleti",
    "-----Orijinal Mesaj",
];

/// "-----Original Message-----" in the languages of the app.
pub(crate) fn original_line(line: &str) -> bool {
    QUOTE_SEPARATORS.iter().any(|s| line.starts_with(s))
}

/// The end of "Jan <jan@x.com> wrote:" in languages without a fixed word in front.
const WROTE: &[&str] = &[
    "napisał:", "napisała:", "napisał(a):", "pisze:",
    "пишет:", "написал:", "написала:", "написал(а):",
    "пише:", "написав:", "написав(ла):",
    "napsal:", "napsala:", "napsal(a):", "yazdı:", "のメール:", "書きました:",
];

/// The line ends with one of WROTE as a whole word, "запише:" is not "пише:". Japanese has
/// no space in front of it.
fn ends_with_wrote(line: &str) -> bool {
    WROTE.iter().any(|w| {
        line.strip_suffix(w)
            .is_some_and(|before| w.starts_with(['の', '書']) || !before.ends_with(char::is_alphabetic))
    })
}

/// "Den mån 4 jan. 2027 kl 09:05 skrev Jan <jan@x.com>:", the verb is in the middle there.
fn nordic_wrote(line: &str) -> bool {
    line.ends_with(':')
        && ((line.starts_with("Den ") && (line.contains(" kl ") || line.contains(" kl. ") || has_time(line))) || line.contains('@'))
        && (line.contains(" skrev ") || line.ends_with(" skrev:"))
}

/// The first paragraph of the quoted original (its separator or its From: header),
/// looked for up to `upto`. None: nothing quoted up to there.
pub fn quote_start(text_of: impl Fn(usize) -> Option<String>, upto: usize) -> Option<usize> {
    for i in 0..=upto {
        let t = text_of(i)?;
        let line = t.trim();
        if original_line(line) || line.starts_with("________________________________") {
            return Some(i);
        }
        let wrote = line.ends_with("wrote:") || line.ends_with("schreef:") || line.ends_with("schrieb:");
        if wrote && (line.starts_with("On ") || line.starts_with("Op ") || line.starts_with("Am ")) {
            return Some(i);
        }
        // the date in front has always a number, a normal sentence seldom
        let wrote = (line.starts_with("El ") && line.ends_with("escribió:"))
            || (line.starts_with("Em ") && line.ends_with("escreveu:"))
            || (line.starts_with("Il ") && line.ends_with("ha scritto:"))
            // no fixed word in front there, so it needs a address or a time
            || ((line.contains('@') || has_time(line)) && ends_with_wrote(line))
            || nordic_wrote(line)
            // gmail in russian has no verb there, only the address
            || (line.contains('@') && has_time(line) && line.ends_with(">:"))
            || line.ends_with("写道：")
            || line.ends_with("写道:");
        if wrote && line.contains(|c: char| c.is_ascii_digit()) {
            return Some(i);
        }
        if header_label(line).is_some_and(|l| FROM_LABELS.contains(&l) && sure_from(&text_of, i, l, line))
            && labelled(&text_of, i + 1)
        {
            return Some(i);
        }
    }
    None
}

/// "09:05" somewhere in the line.
fn has_time(line: &str) -> bool {
    line.as_bytes().windows(4).any(|w| matches!(w, [a, b':', c, d] if [a, c, d].iter().all(|x| x.is_ascii_digit())))
}

/// The word is a piece of a mail address or a link ("jan.peeters@x.com", "www.x.be"),
/// those got red lines in the To line of a quoted mail.
fn in_address(text: &str, r: &Range<usize>) -> bool {
    let stop = |c: char| c.is_whitespace() || "<>;,()\"'[]".contains(c);
    let start = text
        .get(..r.start)
        .and_then(|t| t.rfind(stop).map(|i| i + 1))
        .unwrap_or(0);
    let end = text
        .get(r.end..)
        .and_then(|t| t.find(stop).map(|i| r.end + i))
        .unwrap_or(text.len());
    let token = text.get(start..end).unwrap_or_default();
    token.contains('@') || token.contains("://") || token.starts_with("www.")
}

/// Byte ranges of the words in a text: letters, with ' or - inside a word.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (k, &(i, c)) in chars.iter().enumerate() {
        let inner = (c == '\'' || c == '-' || c == '’')
            && start.is_some()
            && chars.get(k + 1).is_some_and(|(_, n)| n.is_alphabetic());
        if c.is_alphabetic() || inner || (start.is_some() && c.is_ascii_digit()) {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            out.push(s..i);
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

impl Spell {
    /// The loaded languages, in load order.
    pub fn languages(&self) -> Vec<String> {
        self.dicts.iter().map(|(l, _)| l.clone()).collect()
    }

    /// The dictionaries to ask: only `lang` when that one is loaded, else all of them
    /// (a language that was removed later falls back, no mail gets all red).
    fn pick<'a>(&'a self, lang: Option<&'a str>) -> impl Iterator<Item = &'a Dictionary> + 'a {
        let only = lang.filter(|l| self.dicts.iter().any(|(d, _)| d == l));
        self.dicts
            .iter()
            .filter(move |(l, _)| only.is_none_or(|o| o == l))
            .map(|(_, d)| d)
    }

    /// The language the cache is kept under: "" for all.
    fn cache_key<'a>(&self, lang: Option<&'a str>) -> &'a str {
        match lang {
            Some(l) if self.dicts.iter().any(|(d, _)| d == l) => l,
            _ => "",
        }
    }

    /// Right in `lang`, or (None) in any of the loaded languages.
    pub fn check_in(&self, word: &str, lang: Option<&str>) -> bool {
        if skip(word) {
            return true;
        }
        let lower = word.to_lowercase();
        if self.own.read().is_ok_and(|o| o.contains(&lower)) {
            return true;
        }
        self.pick(lang).any(|d| d.check(word))
    }

    /// The wrong words of one paragraph (byte ranges), kept for the next frame.
    pub fn misspelled_in(&self, text: &str, lang: Option<&str>) -> Vec<Range<usize>> {
        let key = self.cache_key(lang);
        if let Ok(c) = self.cache.read()
            && let Some(r) = c.get(key).and_then(|m| m.get(text))
        {
            return r.clone();
        }
        let wrong: Vec<Range<usize>> = words(text)
            .into_iter()
            .filter(|r| !in_address(text, r) && !in_identifier(text, r))
            .filter(|r| !self.check_in(&text[r.clone()], lang))
            .collect();
        if let Ok(mut c) = self.cache.write() {
            if c.len() > 16 {
                c.clear();
            }
            let per = c.entry(key.to_owned()).or_default();
            if per.len() > MAX_CACHED {
                per.clear();
            }
            per.insert(text.to_owned(), wrong.clone());
        }
        wrong
    }

    /// A few suggestions from the first language that has some.
    pub fn suggest_in(&self, word: &str, lang: Option<&str>) -> Vec<String> {
        let mut out = Vec::new();
        for d in self.pick(lang) {
            d.suggest(word, &mut out);
            if !out.is_empty() {
                break;
            }
        }
        out.truncate(6);
        out
    }

    /// Add to the own words (the caller saves them in the settings).
    pub fn learn(&self, word: &str) {
        if let Ok(mut o) = self.own.write() {
            o.insert(word.to_lowercase());
        }
        if let Ok(mut c) = self.cache.write() {
            c.clear();
        }
    }
}

/// the first line of that header
const FROM_LABELS: &[&str] = &[
    "From:", "Van:", "Von:", "De:", "Da:", "Od:", "От:", "Від:", "Från:", "Fra:", "Kimden:",
    "发件人:", "发件人：", "差出人:", "差出人：",
];
/// labels of the header over a quoted mail like outlook writes them, in the languages of the app
const HEADER_LABELS: &[&str] = &[
    "From:", "Sent:", "To:", "Cc:", "Bcc:", "Date:", "Subject:", "Van:", "Verzonden:", "Aan:",
    "Datum:", "Onderwerp:", "Von:", "Gesendet:", "An:", "Betreff:",
    "De:", "Enviado:", "Enviado el:", "Enviada em:", "Para:", "Asunto:", "Assunto:", "Fecha:", "Data:", "Cco:",
    "Da:", "Inviato:", "A:", "Ccn:", "Oggetto:",
    "Od:", "Wysłano:", "Wysłane:", "Do:", "DW:", "UDW:", "Temat:",
    "От:", "Отправлено:", "Кому:", "Копия:", "Скрытая копия:", "Тема:", "Дата:",
    "Від:", "Надіслано:", "Копія:", "Прихована копія:",
    "Odesláno:", "Komu:", "Kopie:", "Skrytá kopie:", "Předmět:",
    "Från:", "Skickat:", "Till:", "Kopia:", "Hemlig kopia:", "Ämne:",
    "Fra:", "Sendt:", "Til:", "Kopi:", "Blindkopi:", "Emne:", "Dato:",
    "Kimden:", "Gönderildi:", "Kime:", "Bilgi:", "Gizli:", "Konu:", "Tarih:",
    "差出人:", "送信日時:", "宛先:", "件名:", "日付:",
    "差出人：", "送信日時：", "宛先：", "件名：", "日付：",
    "发件人:", "发送时间:", "收件人:", "抄送:", "密送:", "主题:", "日期:",
    "发件人：", "发送时间：", "收件人：", "抄送：", "密送：", "主题：", "日期：",
];
/// a header has a few lines, more than this back is no header anymore
const HEADER_MAX: usize = 12;

fn header_label(text: &str) -> Option<&'static str> {
    let t = text.trim_start();
    HEADER_LABELS.iter().copied().find(|l| {
        t.get(..l.len()).is_some_and(|h| h.eq_ignore_ascii_case(l))
    })
}

fn labelled(text_of: impl Fn(usize) -> Option<String>, block: usize) -> bool {
    text_of(block).is_some_and(|t| header_label(&t).is_some())
}

/// "Od: 9:00, Do: 17:00" are hours and "Od: poniedziałku mam urlop" is a sentence, so after
/// these a mail needs an address or two more lines of the header.
fn sure_from(text_of: impl Fn(usize) -> Option<String>, block: usize, label: &str, line: &str) -> bool {
    !matches!(label, "Da:" | "Od:" | "Fra:" | "Från:")
        || line.contains('@')
        || (labelled(&text_of, block + 1) && labelled(&text_of, block + 2))
}

/// The block is a line of the From:/To:/Cc: header of a quoted mail: those are names
/// and addresses, no words to check. The header starts at a From: line and goes on
/// while the lines have a label.
pub fn in_quote_header(text_of: impl Fn(usize) -> Option<String>, block: usize) -> bool {
    for i in (block.saturating_sub(HEADER_MAX)..=block).rev() {
        let Some(t) = text_of(i) else {
            return false;
        };
        match header_label(&t) {
            Some(l) if FROM_LABELS.contains(&l) => return sure_from(&text_of, i, l, &t),
            Some(_) => {}
            None => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_case_and_code_names_are_skipped() {
        assert!(skip("VNet"));
        assert!(skip("NetworkAclsValidationFailure"));
        assert!(skip("mixedCase"));
        assert!(!skip("Hello"));
        let t = "see max_size and v2.beta, build-42-x or foo.bar.baz here.";
        let found: Vec<&str> = words(t)
            .into_iter()
            .filter(|r| in_identifier(t, r))
            .map(|r| &t[r])
            .collect();
        assert!(found.contains(&"max") && found.contains(&"beta") && found.contains(&"foo"), "{found:?}");
        // a plain word at the end of a sentence is still checked
        assert!(!found.contains(&"here") && !found.contains(&"see"), "{found:?}");
    }

    #[test]
    fn the_quoted_original_starts_at_its_separator_or_header() {
        let lines = ["Hi,", "thanks", "", "From: Ann <a@example.com>", "Sent: Monday", "Subject: x", "NetworkAcls"];
        let of = |i: usize| lines.get(i).map(|s| s.to_string());
        assert_eq!(quote_start(of, 6), Some(3));
        assert_eq!(quote_start(of, 2), None);
        let sep = ["Hi", "-----Original Message-----", "text"];
        assert_eq!(quote_start(|i: usize| sep.get(i).map(|s| s.to_string()), 2), Some(1));
        let wrote = ["ok", "On Mon, 1 Dec 2026, Ann wrote:", "old"];
        assert_eq!(quote_start(|i: usize| wrote.get(i).map(|s| s.to_string()), 2), Some(1));
        // a From: line in the own text without a header after it is no quote
        let own = ["From: the team", "we did it"];
        assert_eq!(quote_start(|i: usize| own.get(i).map(|s| s.to_string()), 1), None);
    }

    #[test]
    fn the_header_of_a_quote_is_skipped() {
        let doc = ["Hi Ann,", "To: do this first", "", "From: Jan Peeters <jan@example.com>", "Sent: Monday", "To: Ann Smit; Piet", "cc: Mieke", "Subject: plan", "The text"];
        let of = |i: usize| doc.get(i).map(|s| (*s).to_owned());
        let got: Vec<bool> = (0..doc.len()).map(|i| in_quote_header(of, i)).collect();
        assert_eq!(got, [false, false, false, true, true, true, true, true, false]);
    }

    /// a reply made with the german screen has german labels above the quoted mail
    #[test]
    fn german_quote_header_has_no_words_to_check() {
        let doc = ["Hallo", "Von: Jan Peeters", "Gesendet: Montag", "An: Kim", "Cc: Bo", "Betreff: Planung", "Guten Tag"];
        let of = |i: usize| doc.get(i).map(|s| s.to_string());
        let got: Vec<bool> = (0..doc.len()).map(|i| in_quote_header(of, i)).collect();
        assert_eq!(got, [false, true, true, true, true, true, false]);
        assert_eq!(quote_start(of, 6), Some(1));
    }

    #[test]
    fn other_quote_headers_have_no_words_to_check() {
        for doc in [
            ["Hola", "De: Jan", "Enviado: lunes", "Para: Kim", "Asunto: plan", "Buenos días"],
            ["Oi", "De: Jan", "Enviado: segunda", "Para: Kim", "Assunto: plano", "Bom dia"],
            ["Ciao", "Da: Jan", "Inviato: lunedì", "A: Kim", "Oggetto: piano", "Buongiorno"],
            ["Cześć", "Od: Jan", "Wysłano: poniedziałek", "Do: Kim", "Temat: plan", "Dzień dobry"],
            ["Привет", "От: Jan", "Отправлено: понедельник", "Кому: Kim", "Тема: план", "Добрый день"],
            ["Вітаю", "Від: Jan", "Надіслано: понеділок", "Кому: Kim", "Тема: план", "Добрий день"],
            ["Ahoj", "Od: Jan", "Odesláno: pondělí", "Komu: Kim", "Předmět: plán", "Dobrý den"],
            ["Hej", "Från: Jan", "Skickat: måndag", "Till: Kim", "Ämne: plan", "God morgon"],
            ["Hej", "Fra: Jan", "Sendt: mandag", "Til: Kim", "Emne: plan", "Godmorgen"],
            ["Merhaba", "Kimden: Jan", "Gönderildi: Pazartesi", "Kime: Kim", "Konu: plan", "Günaydın"],
            ["こんにちは", "差出人: Jan", "送信日時: 月曜日", "宛先: Kim", "件名: 計画", "おはよう"],
            ["こんにちは", "差出人：Jan", "送信日時：月曜日", "宛先：Kim", "件名：計画", "おはよう"],
            ["你好", "发件人: Jan", "发送时间: 星期一", "收件人: Kim", "主题: 计划", "早上好"],
            ["你好", "发件人：Jan", "发送时间：星期一", "收件人：Kim", "主题：计划", "早上好"],
        ] {
            let of = |i: usize| doc.get(i).map(|s| s.to_string());
            let got: Vec<bool> = (0..doc.len()).map(|i| in_quote_header(of, i)).collect();
            assert_eq!(got, [false, true, true, true, true, false], "{}", doc[0]);
            assert_eq!(quote_start(of, 5), Some(1));
        }
        for line in [
            "-----Mensaje original-----",
            "-----Mensagem original-----",
            "-----Messaggio originale-----",
            "-----Wiadomość oryginalna-----",
            "-----Исходное сообщение-----",
            "------------------ 原始邮件 ------------------",
            "-----Оригінальне повідомлення-----",
            "-----Původní zpráva-----",
            "-----Ursprungligt meddelande-----",
            "-----Oprindelig meddelelse-----",
            "-----Opprinnelig melding-----",
            "-----Özgün İleti-----",
            "________________________________",
            "пн, 4 січ. 2027 р. о 09:05 Jan <jan@x.com> пише:",
            "po 4. 1. 2027 v 9:05 odesílatel Jan <jan@x.com> napsal:",
            "Den mån 4 jan. 2027 kl 09:05 skrev Jan <jan@x.com>:",
            "Den man. 4. jan. 2027 kl. 09.05 skrev Jan <jan@x.com>:",
            "man. 4. jan. 2027 kl. 09:05 skrev Jan <jan@x.com>:",
            "Den 4. jan. 2027 kl. 09.05 skrev Jan:",
            "Den 04.01.2027 09:05, skrev Ola Nordmann:",
            "Jan <jan@x.com>, 4 Oca 2027 Pzt, 09:05 tarihinde şunu yazdı:",
            "2027年1月4日(月) 9:05 Jan <jan@x.com>のメール:",
            "El lun, 4 ene 2027 a las 9:05, Jan (<jan@x.com>) escribió:",
            "Em seg., 4 de jan. de 2027 às 09:05, Jan <jan@x.com> escreveu:",
            "Il giorno lun 4 gen 2027 alle ore 09:05 Jan <jan@x.com> ha scritto:",
            "pon., 4 sty 2027 o 09:05 Jan <jan@x.com> napisał(a):",
            "пн, 4 янв. 2027 г. в 09:05, Jan <jan@x.com>:",
            "04.01.2027 09:05, Jan пишет:",
            "W dniu 4.01.2027 o 09:05, Jan pisze:",
            "Jan <jan@x.com> 于2027年1月4日周一 09:05写道：",
        ] {
            assert_eq!(quote_start(|_| Some(line.to_string()), 0), Some(0), "{line}");
        }
        let mail = ["De: Jan", "Fecha: lunes", "Para: Kim"];
        assert_eq!(quote_start(|i| mail.get(i).map(|s| s.to_string()), 2), Some(0));
        assert_eq!(quote_start(|_| Some("El jefe escribió:".to_string()), 0), None);
        for own in ["W mailu z 3 maja Jan napisał:", "В письме от 5 мая он написал:", "Пароль от 2 ящика <box@x.ru>:", "Jag skrev 3 saker:", "Den 3. maj skrev jeg til klubben:", "Vi ses kl 15:00, jag skrev adressen här:", "О 9:05 Іван запише:", "V dopise z 3. května napsal:"] {
            assert_eq!(quote_start(|_| Some(own.to_string()), 0), None, "{own}");
        }
        let hours = ["Od: 9:00", "Do: 17:00", "Do zobaczenia"];
        assert_eq!(quote_start(|i| hours.get(i).map(|s| s.to_string()), 2), None);
        let hours_no = ["Fra: 9:00", "Til: 17:00", "Ha det"];
        assert_eq!(quote_start(|i| hours_no.get(i).map(|s| s.to_string()), 2), None);
        let own = |i: usize| ["Od: poniedziałku mam urlop", "Do zobaczenia"].get(i).map(|s| s.to_string());
        assert!(!in_quote_header(own, 0));
        let hours_at = |i: usize| hours.get(i).map(|s| s.to_string());
        assert!(!in_quote_header(hours_at, 0) && !in_quote_header(hours_at, 1));
        // a sentence that only starts like one is no header
        let text = ["De: nada", "Hasta luego"];
        assert_eq!(quote_start(|i| text.get(i).map(|s| s.to_string()), 1), None);
    }

    #[test]
    fn words_and_what_is_skipped() {
        let t = "Hello wrld, it's e-mail INC000123 BTC and bob@x.com";
        let w: Vec<&str> = words(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(
            w,
            [
                "Hello",
                "wrld",
                "it's",
                "e-mail",
                "INC000123",
                "BTC",
                "and",
                "bob",
                "x",
                "com"
            ]
        );
        let r = t.find("bob").map(|i| i..i + 3).unwrap_or_default();
        assert!(in_address(t, &r));
        let r = t.find("wrld").map(|i| i..i + 4).unwrap_or_default();
        assert!(!in_address(t, &r));
        assert!(skip("INC000123"));
        assert!(skip("早上好") && skip("おはよう") && !skip("señor"));
        assert!(skip("BTC"));
        assert!(skip("x"));
        assert!(!skip("wrld"));
    }

    #[test]
    fn a_small_dictionary_finds_the_wrong_word() {
        let aff = "SET UTF-8\n";
        let dic = "3\nhello\nworld\nyou\n";
        let spell = Spell {
            dicts: vec![("x".into(), Dictionary::new(aff, dic).unwrap())],
            own: RwLock::new(Default::default()),
            cache: RwLock::new(HashMap::new()),
        };
        let t = "hello wrld you";
        let bad: Vec<&str> = spell.misspelled_in(t, None).into_iter().map(|r| &t[r]).collect();
        assert_eq!(bad, ["wrld"]);
        spell.learn("wrld");
        assert!(spell.misspelled_in(t, None).is_empty());
    }

    /// With the en_US dictionary of the system, when there is one (cargo test -- --ignored).
    #[test]
    #[ignore]
    fn the_system_english_dictionary_works() {
        let t = std::time::Instant::now();
        let Some(d) = load_one("en_US") else {
            return;
        };
        eprintln!("en_US loaded in {} ms", t.elapsed().as_millis());
        let spell = Spell {
            dicts: vec![("en_US".into(), d)],
            own: RwLock::new(Default::default()),
            cache: RwLock::new(HashMap::new()),
        };
        let text = "Please find the screenshots atached for your refrence.";
        let bad: Vec<&str> = spell
            .misspelled_in(text, None)
            .into_iter()
            .map(|r| &text[r])
            .collect();
        assert_eq!(bad, ["atached", "refrence"]);
        assert!(spell.suggest_in("refrence", None).iter().any(|s| s == "reference"));
    }

    fn two_languages() -> Spell {
        let aff = "SET UTF-8\n";
        let en = Dictionary::new(aff, "3\nhello\nworld\nhouse\n").unwrap();
        let nl = Dictionary::new(aff, "3\nhallo\nwereld\nhuis\n").unwrap();
        Spell {
            dicts: vec![("en_US".into(), en), ("nl_NL".into(), nl)],
            own: RwLock::new(Default::default()),
            cache: RwLock::new(HashMap::new()),
        }
    }

    #[test]
    fn one_language_per_mail_checks_only_that_one() {
        let spell = two_languages();
        let t = "hello wereld huis";
        let bad = |lang| -> Vec<String> {
            spell
                .misspelled_in(t, lang)
                .into_iter()
                .map(|r| t[r].to_owned())
                .collect()
        };
        // all languages: like before, every word is known somewhere
        assert!(bad(None).is_empty());
        assert_eq!(bad(Some("en_US")), ["wereld", "huis"]);
        assert_eq!(bad(Some("nl_NL")), ["hello"]);
        // the cache keeps them apart, asking again gives the same
        assert_eq!(bad(Some("en_US")), ["wereld", "huis"]);
        assert!(bad(None).is_empty());
        // a language that is not loaded falls back to all
        assert!(bad(Some("de_DE")).is_empty());
        assert!(spell.check_in("huis", Some("nl_NL")));
        assert!(!spell.check_in("huis", Some("en_US")));
        assert_eq!(spell.languages(), ["en_US", "nl_NL"]);
    }

    #[test]
    fn own_words_count_in_every_language() {
        let spell = two_languages();
        spell.learn("kopermail");
        assert!(spell.check_in("Kopermail", Some("en_US")));
        assert!(spell.check_in("kopermail", Some("nl_NL")));
    }

    #[test]
    fn remove_refuses_odd_names() {
        assert!(remove_own("../etc/passwd").is_err());
        assert!(remove_own("").is_err());
        assert!(!own_installed("a/b"));
    }
}
