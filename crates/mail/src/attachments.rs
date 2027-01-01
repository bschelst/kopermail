// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Received attachments: list them and save one to disk.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::Value;
use session::FetchRequest;

use crate::actions::message_path;
use crate::api::MailApi;
use crate::parse::field;
use crate::sync::encode_segment;

/// up to here a attachment comes in one answer of the page, bigger ones in pieces
/// (session::Piece). Also the cap for things that only come in one go: a attached
/// mail as MIME and the pictures in the text
pub const ONE_GO_BYTES: u64 = 6 * 1024 * 1024;
/// the biggest attachment outlook itself takes, a bigger file is a link
pub const MAX_DOWNLOAD_BYTES: u64 = 150 * 1024 * 1024;
const MAX_LIST: usize = 250;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AttachmentInfo {
    pub id: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
    /// pictures in the body, outlook hides them from the attachment list
    pub inline: bool,
    /// an attached mail or calendar item, that has no file bytes
    pub is_item: bool,
    /// the cid an inline picture is known by in the html
    pub content_id: Option<String>,
    /// a cloud attachment (OneDrive, SharePoint): the link instead of a file
    pub link: Option<String>,
}

fn s(v: &Value, k: &str) -> String {
    field(v, k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect()
}

/// The list in the shape of the web api, also from an .eml (imapmail::read_eml).
pub fn parse_attachment_list(v: &Value) -> Vec<AttachmentInfo> {
    parse_list(v)
}

pub(crate) fn parse_list(v: &Value) -> Vec<AttachmentInfo> {
    let Some(items) = field(v, "value").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|a| {
            let id = s(a, "Id");
            if id.is_empty() {
                return None;
            }
            let kind = s(a, "@odata.type").to_ascii_lowercase();
            let content_type = s(a, "ContentType");
            let is_item = kind.contains("itemattachment");
            let name = if is_item { s(a, "Name") } else { file_name(&s(a, "Name"), &content_type) };
            Some(AttachmentInfo {
                id,
                name,
                content_type,
                size: field(a, "Size").and_then(Value::as_u64).unwrap_or(0),
                inline: field(a, "IsInline")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                is_item,
                content_id: Some(s(a, "ContentId"))
                    .map(|c| c.trim_matches(['<', '>']).to_owned())
                    .filter(|c| !c.is_empty()),
                link: kind
                    .contains("referenceattachment")
                    .then(|| s(a, "SourceUrl"))
                    .and_then(|u| crate::format::safe_link(&u)),
            })
        })
        .take(MAX_LIST)
        .collect()
}

/// A mail attached as file (message/rfc822) comes often with a name like "attachment-2"
/// without extension. Then it was a unknown type, open was grey and the saved file did
/// not open in a mail program. It gets .eml, other names stay as they are
fn file_name(name: &str, content_type: &str) -> String {
    let mime = content_type.split(';').next().unwrap_or_default().trim();
    // message/global is the same with utf-8 headers (rfc 6532)
    let a_mail = mime.eq_ignore_ascii_case("message/rfc822") || mime.eq_ignore_ascii_case("message/global");
    if !a_mail || name.to_ascii_lowercase().ends_with(".eml") {
        return name.to_owned();
    }
    let stem = name.trim();
    if stem.is_empty() { "attached mail.eml".to_owned() } else { format!("{stem}.eml") }
}

/// The file name of a attached item (mail, event) that goes along as .eml
pub fn eml_name(name: &str) -> String {
    file_name(name, "message/rfc822")
}

pub async fn list(api: &impl MailApi, message_id: &str) -> Result<Vec<AttachmentInfo>> {
    // no $select: ContentBytes is not in a list answer anyway, and @odata.type must stay
    let path = format!("{}/attachments", message_path(message_id));
    let v = api
        .request(FetchRequest::get(path))
        .await?
        .context("no attachment list")?;
    Ok(parse_list(&v))
}

/// The bytes of one file attachment.
pub async fn download(
    api: &impl MailApi,
    message_id: &str,
    info: &AttachmentInfo,
) -> Result<Vec<u8>> {
    if info.link.is_some() {
        bail!("{} is a link, open it instead", info.name);
    }
    if info.is_item {
        bail!("{} is an attached item, open it in outlook web", info.name);
    }
    if info.size > MAX_DOWNLOAD_BYTES {
        bail!(
            "{} is {} MB, files over {} MB can not be saved",
            info.name,
            info.size / (1024 * 1024),
            MAX_DOWNLOAD_BYTES / (1024 * 1024)
        );
    }
    let path = format!(
        "{}/attachments/{}",
        message_path(message_id),
        encode_segment(&info.id)
    );
    if info.size > ONE_GO_BYTES {
        return in_pieces(api, &path, info.size).await;
    }
    let v = api
        .request(FetchRequest::get(path))
        .await?
        .context("the attachment came back empty")?;
    let b64 = field(&v, "ContentBytes")
        .and_then(Value::as_str)
        .context("the attachment has no content")?;
    decode_all(b64)
}

fn decode_all(b64: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .context("the attachment content is broken")
}

/// base64 of the biggest file, with some room: the size outlook gives is not exact
const MAX_B64_CHARS: u64 = MAX_DOWNLOAD_BYTES / 3 * 4 + 1024 * 1024;

/// one big attachment at a time: the page keeps 2 at most, more at once push eachother
/// out and then every slice fetches the whole file again
static ONE_BIG: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// The most base64 a attachment of `size` bytes can have (0 is unknown). The size outlook
/// gives is not exact, so a tenth more and at least 1 MiB slack
fn b64_limit(size: u64) -> u64 {
    if size == 0 {
        return MAX_B64_CHARS;
    }
    let b64 = size.saturating_mul(4) / 3;
    MAX_B64_CHARS.min(b64.saturating_add((b64 / 10).max(1 << 20)))
}

/// The bytes of a big attachment, slice by slice. When the page lost the file half way
/// (kept to long or pushed out) it starts over once, a second time is a error
async fn in_pieces(api: &impl MailApi, path: &str, size: u64) -> Result<Vec<u8>> {
    let _turn = ONE_BIG
        .acquire()
        .await
        .context("the download queue is closed")?;
    match pieces_once(api, path, size).await? {
        Some(bytes) => Ok(bytes),
        None => pieces_once(api, path, size)
            .await?
            .context("the page lost the attachment twice, try again"),
    }
}

/// One go through all slices, None when the page says the file is gone. Each slice
/// is decoded when it comes, so the base64 is never whole in memory. A api without
/// pieces (imap) answers the whole attachment at once, that is good too
async fn pieces_once(api: &impl MailApi, path: &str, size: u64) -> Result<Option<Vec<u8>>> {
    let limit = b64_limit(size);
    let mut bytes = Vec::new();
    let mut got = 0u64;
    let mut first_total = None;
    loop {
        let piece = session::Piece {
            offset: got,
            len: session::MAX_PIECE_CHARS,
        };
        let v = ask_piece(api, path, piece).await?;
        if got == 0
            && let Some(all) = field(&v, "ContentBytes").and_then(Value::as_str)
        {
            return decode_all(all).map(Some);
        }
        if v["PieceGone"].as_bool() == Some(true) {
            return Ok(None);
        }
        let total = v["PieceTotal"].as_u64().context("the attachment has no content")?;
        let data = v["PieceData"].as_str().context("the attachment has no content")?;
        let first = *first_total.get_or_insert(total);
        check_slice(piece, total, first, data.len() as u64, limit)?;
        if bytes.capacity() == 0 {
            // grows not by doubling, a 150 MB file twice in memory is to much
            bytes.reserve_exact((total / 4 * 3 + 3) as usize);
        }
        base64::engine::general_purpose::STANDARD
            .decode_vec(data, &mut bytes)
            .context("the attachment content is broken")?;
        got += data.len() as u64;
        if got >= total {
            return Ok(Some(bytes));
        }
    }
}

/// A slice that does not fit stops it, else this goes round for ever or gives a broken
/// file: to big, a other total then the first time, more then asked, or short before
/// the end (also a empty one)
fn check_slice(piece: session::Piece, total: u64, first: u64, len: u64, limit: u64) -> Result<()> {
    if total > limit {
        bail!("the attachment is bigger then it said");
    }
    if total != first || len > piece.len || piece.offset + len > total {
        bail!("the attachment changed while it came in, try again");
    }
    if piece.offset + len < total && len != piece.len {
        bail!("the attachment stopped half way, try again");
    }
    Ok(())
}

/// One slice. A slice the page or the session gave up on is a slow link, that says so
async fn ask_piece(api: &impl MailApi, path: &str, piece: session::Piece) -> Result<Value> {
    let req = FetchRequest {
        piece: Some(piece),
        ..FetchRequest::get(path.to_owned())
    };
    match api.request(req).await {
        Ok(v) => v.context("the attachment came back empty"),
        Err(e) if too_slow(&e) => {
            tracing::warn!("attachment piece at {} stopped: {e:#}", piece.offset);
            bail!("the download was too slow and was stopped, try again")
        }
        Err(e) => Err(e),
    }
}

/// the page aborts the fetch (AbortError), or the session stops waiting (timed out)
fn too_slow(e: &anyhow::Error) -> bool {
    let text = format!("{e:#}");
    text.contains("AbortError") || text.contains("timed out")
}

/// Inline pictures of a mail as (cid, data url), for the html renderer. Pictures that
/// fail or are too big are left out, the mail then shows an empty box there.
pub async fn inline_images(
    api: &impl MailApi,
    message_id: &str,
    list: &[AttachmentInfo],
) -> Vec<(String, String)> {
    data_urls(&inline_files(api, message_id, list).await)
}

/// The pictures as (cid, data url), for the html renderer.
pub fn data_urls(files: &[InlineFile]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|f| {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&f.bytes);
            (f.cid.clone(), format!("data:{};base64,{b64}", f.content_type))
        })
        .collect()
}

/// How many mails the pictures are kept of, in memory only.
const RECENT_MAILS: usize = 4;

/// ((the cache of the account, mail id), its attachment list, its pictures as (cid, bytes))
type Recent = ((String, String), Vec<AttachmentInfo>, Vec<(String, Vec<u8>)>);

/// The pictures the reader got lately. A reply right after needs them again, over a
/// slow connection that was a second 40 s wait (24 s for the list alone was seen).
static RECENT: std::sync::Mutex<Vec<Recent>> = std::sync::Mutex::new(Vec::new());

/// The pictures of one mail that are kept at most, a bigger mail is not kept.
const RECENT_MAIL_BYTES: usize = 8 * 1024 * 1024;
/// All kept pictures together at most, the oldest mail goes first.
const RECENT_TOTAL_BYTES: usize = 16 * 1024 * 1024;

fn recent_bytes(e: &Recent) -> usize {
    e.2.iter().map(|(_, b)| b.len()).sum()
}

/// Keep the list and pictures of a mail the reader just fetched. `owner` is the cache of
/// its account (`Store::owner`): the id alone can be a mail of an other account too.
pub fn remember_pictures(owner: &str, message_id: &str, list: &[AttachmentInfo], files: &[InlineFile]) {
    let Ok(mut r) = RECENT.lock() else {
        return;
    };
    r.retain(|e| (e.0.0.as_str(), e.0.1.as_str()) != (owner, message_id));
    let size: usize = files.iter().map(|f| f.bytes.len()).sum();
    if size > RECENT_MAIL_BYTES {
        // a reply on it fetches them again, better than 25 MB kept in memory
        return;
    }
    let pics = files.iter().map(|f| (f.cid.clone(), f.bytes.clone())).collect();
    r.push(((owner.to_owned(), message_id.to_owned()), list.to_vec(), pics));
    while r.len() > RECENT_MAILS || r.iter().map(recent_bytes).sum::<usize>() > RECENT_TOTAL_BYTES {
        r.remove(0);
    }
}

/// An account goes (or is locked): its pictures may not stay in memory.
pub fn forget_pictures() {
    if let Ok(mut r) = RECENT.lock() {
        r.clear();
    }
}

/// The list and the pictures (cid, bytes) the reader kept of a mail, if any.
pub fn recall_pictures(owner: &str, message_id: &str) -> Option<(Vec<AttachmentInfo>, Vec<(String, Vec<u8>)>)> {
    let r = RECENT.lock().ok()?;
    r.iter()
        .find(|e| (e.0.0.as_str(), e.0.1.as_str()) == (owner, message_id))
        .map(|e| (e.1.clone(), e.2.clone()))
}

/// A picture in the body of a mail, with its bytes (for a reply: shown in the quote and
/// sent along, else the quote had grey boxes).
pub struct InlineFile {
    pub cid: String,
    pub name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// The pictures of the body (those with a content id), at most 30, only real pictures.
pub async fn inline_files(
    api: &impl MailApi,
    message_id: &str,
    list: &[AttachmentInfo],
) -> Vec<InlineFile> {
    inline_files_checked(api, message_id, list).await.0
}

/// The same, and if every picture came: false when a download failed (a timeout, too
/// many requests), then it is worth to ask again.
pub async fn inline_files_checked(
    api: &impl MailApi,
    message_id: &str,
    list: &[AttachmentInfo],
) -> (Vec<InlineFile>, bool) {
    const MAX_INLINE: usize = 30;
    let mut out = Vec::new();
    let mut all = true;
    for a in list
        .iter()
        // a picture in the text comes in one go, a giant one stays a empty box
        .filter(|a| a.content_id.is_some() && a.size <= ONE_GO_BYTES)
        .take(MAX_INLINE)
    {
        let Some(cid) = a.content_id.clone() else {
            continue;
        };
        // a logo comes often as octet-stream or without type, the bytes tell more
        let named = a.content_type.to_ascii_lowercase();
        let maybe_image = named.starts_with("image/")
            || named.is_empty()
            || named.starts_with("application/octet-stream");
        if !maybe_image {
            continue;
        }
        match download(api, message_id, a).await {
            Ok(bytes) => {
                let Some(ct) = image_type(&bytes) else {
                    tracing::debug!("inline part is no picture we know");
                    continue;
                };
                out.push(InlineFile {
                    cid,
                    name: a.name.clone(),
                    content_type: ct.to_owned(),
                    bytes,
                });
            }
            Err(e) => {
                tracing::debug!("inline picture: {e:#}");
                all = false;
            }
        }
    }
    (out, all)
}

/// The picture type from the first bytes, the content type of the mail lies often.
/// Svg is left out on purpose, it can carry script.
pub fn image_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"BM") {
        Some("image/bmp")
    } else if b.starts_with(&[0, 0, 1, 0]) {
        Some("image/x-icon")
    } else {
        None
    }
}

/// linux and windows both allow 255 bytes for one name, keep room for " (99)"
const MAX_NAME_BYTES: usize = 200;

/// Cut to `max` bytes on a char boundary, the extension stays when it is short.
fn shorten(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_owned();
    }
    let ext = name
        .rfind('.')
        .map(|i| &name[i..])
        .filter(|e| e.len() <= 16)
        .unwrap_or("");
    let mut cut = max - ext.len();
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{ext}", &name[..cut])
}

/// Characters that turn the text around: "invoice<202e>fdp.exe" shows as a pdf.
pub fn turns_text(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A name that is safe on linux and windows: no path, no reserved characters or names.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out: String = base
        .chars()
        .map(|c| {
            if c.is_control() || turns_text(c) || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    out = shorten(out.trim().trim_end_matches(['.', ' ']), MAX_NAME_BYTES);
    // windows ignores spaces and dots after a device name: "con .txt" is CON too
    let stem = out
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if out.is_empty() || out == "." || out == ".." {
        "attachment".into()
    } else if reserved {
        format!("_{out}")
    } else {
        out
    }
}

/// `dir/name`, or `dir/name (2)` and so on when it exists. Never overwrites.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let name = safe_file_name(name);
    let first = dir.join(&name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name.as_str(), ""),
    };
    (2..10_000)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Write without following an existing file, create_new fails when the name got taken.
pub fn save_to(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let path = save_new(dir, name, bytes)?;
    mark_from_internet(&path);
    Ok(path)
}

/// Same, for a file we made ourself (an export): no mark that it came from outside.
pub fn save_new(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    let path = free_path(dir, name);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    f.write_all(bytes)?;
    Ok(path)
}

/// Windows: the file came from outside (the Mark of the Web, like a browser download).
/// Office opens it in protected view then and blocks its macros, Windows asks before a
/// program runs. Not on NTFS (a usb stick in FAT): nothing to mark, that is fine
pub fn mark_from_internet(path: &Path) {
    #[cfg(windows)]
    {
        let mut ads = path.as_os_str().to_owned();
        ads.push(":Zone.Identifier");
        if let Err(e) = std::fs::write(&ads, "[ZoneTransfer]\r\nZoneId=3\r\n") {
            tracing::debug!("no internet mark on a saved file: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}


/// An attached mail (item attachment) as MIME, to keep or open as a .eml. The server
/// makes the MIME of the item, like it does for a mail itself.
pub async fn item_mime(api: &impl MailApi, message_id: &str, info: &AttachmentInfo) -> Result<String> {
    if !info.is_item {
        bail!("{} is no attached item", info.name);
    }
    let path = format!(
        "{}/attachments/{}/$value",
        message_path(message_id),
        encode_segment(&info.id)
    );
    // the size of the list first: no use to fetch a giant one, the answer comes in
    // one piece. The cap after stays, the size in the list is only a hint
    if info.size > ONE_GO_BYTES {
        bail!("too big to open here (over {} MB)", ONE_GO_BYTES / (1024 * 1024));
    }
    let mime = api.raw(FetchRequest::get(path)).await?;
    if mime.trim().is_empty() {
        bail!("the attached item came back empty");
    }
    if mime.len() as u64 > ONE_GO_BYTES {
        bail!("too big to open here (over {} MB)", ONE_GO_BYTES / (1024 * 1024));
    }
    Ok(mime)
}

/// The file a attached item becomes: (name, content type). The server gives a mail as
/// MIME, but a event can come as iCalendar, that one is a .ics and no mail
pub fn item_file_kind(name: &str, content: &str) -> (String, &'static str) {
    let head: String = content.trim_start().chars().take(15).collect();
    if head.eq_ignore_ascii_case("BEGIN:VCALENDAR") {
        let stem = name.trim();
        let name = if stem.is_empty() {
            "event.ics".to_owned()
        } else if stem.to_ascii_lowercase().ends_with(".ics") {
            stem.to_owned()
        } else {
            format!("{stem}.ics")
        };
        return (name, "text/calendar");
    }
    (eml_name(name), "message/rfc822")
}

/// A file that can run code when it is opened: everything that is not on the list of
/// known harmless types. Those are only saved, never opened from a mail with one
/// click. A list of bad types always missed one (chm, jnlp, html, svg, one...)
pub fn is_risky_file(name: &str) -> bool {
    risky_reason(name).is_some()
}

/// Why a file is not opened from the app, in plain words; None for a harmless one.
/// The safe list decides, the kinds below only give a better reason then
/// "unknown" for the ones we know
pub fn risky_reason(name: &str) -> Option<&'static str> {
    let ext_of = |n: &str| {
        n.rsplit_once('.')
            .map(|(_, e)| e.trim().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let mut ext = ext_of(name);
    if SAFE.contains(&ext.as_str()) {
        // the name on disk counts too: a long name is cut, and "x.exe.<spaces>pdf" can
        // end on .exe then
        ext = ext_of(&safe_file_name(name));
        if SAFE.contains(&ext.as_str()) {
            return None;
        }
    }
    const PROGRAMS: &[&str] = &[
        "exe", "com", "scr", "pif", "msi", "msp", "msix", "appx", "appxbundle", "bat", "cmd",
        "ps1", "psm1", "psd1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "cpl", "msc",
        "lnk", "url", "reg", "inf", "scf", "jar", "jnlp", "sh", "bash", "zsh", "csh", "ksh",
        "command", "py", "pyw", "pl", "rb", "php", "lua", "desktop", "appimage", "run", "bin",
        "deb", "rpm", "apk", "flatpakref", "snap", "app", "pkg", "dmg", "mpkg", "scpt",
        "applescript", "workflow", "gadget", "application", "settingcontent-ms", "chm", "dll",
        "sys", "drv", "ocx", "so", "dylib", "elf", "out", "xll", "webloc",
    ];
    const WEB: &[&str] = &[
        "html", "htm", "xhtml", "shtml", "mht", "mhtml", "svg", "svgz", "xml", "xsl", "xslt",
    ];
    const MACROS: &[&str] = &[
        "docm", "dotm", "xlsm", "xltm", "xlam", "xlsb", "xla", "pptm", "potm", "ppsm",
        "ppam", "sldm", "accdb", "accde", "mdb", "mde", "pub",
    ];
    const DISKS: &[&str] = &["iso", "img", "vhd", "vhdx", "udf"];
    let e = ext.as_str();
    Some(if PROGRAMS.contains(&e) {
        lang::tr!("Programs and scripts can harm your computer")
    } else if WEB.contains(&e) {
        lang::tr!("Web pages can run scripts in your browser")
    } else if MACROS.contains(&e) {
        lang::tr!("This file can hold macros")
    } else if e == "rtf" {
        lang::tr!("Rich text files can hold hidden objects")
    } else if e == "msg" {
        lang::tr!("Outlook item files can hold hidden files")
    } else if e == "one" || e == "onepkg" {
        lang::tr!("OneNote files can hold hidden files")
    } else if DISKS.contains(&e) {
        lang::tr!("Disk images can hide programs")
    } else {
        // no extension too: unknown what it does
        lang::tr!("Unknown file type")
    })
}

/// The one line every place shows when it does not open a file
pub fn risky_notice(name: &str) -> Option<String> {
    risky_reason(name).map(|r| not_opened_notice(name, r))
}

/// same wording as risky_notice, for a caller that has the reason already
pub fn not_opened_notice(name: &str, reason: &str) -> String {
    lang::tr!("{name} was not opened: {reason}. Save it and open it yourself if you trust it.", name = name, reason = reason)
}

// documents without macros, pictures, sound and video, text, archives, mail and
// calendar. No html or svg: those run script in the browser they open in. No rtf
// (ole objects, the word exploits) and no msg (outlook opens what is in it)
const SAFE: &[&str] = &[
    "pdf", "txt", "csv", "tsv", "log", "md", "json",
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "odg", "pages",
    "numbers", "key", "vsdx", "epub",
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "avif", "ico",
    "mp3", "m4a", "wav", "ogg", "oga", "flac", "aac", "opus", "mp4", "m4v", "mov", "avi",
    "mkv", "webm", "wmv",
    "zip", "7z", "gz", "tgz", "bz2", "xz", "tar", "rar",
    "eml", "ics", "vcs", "vcf",
];

#[cfg(test)]
mod tests {
    #[test]
    fn picture_type_from_bytes() {
        use super::image_type;
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(image_type(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(image_type(b"GIF89a.."), Some("image/gif"));
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_type(b"<svg onload=x>"), None);
        assert_eq!(image_type(b""), None);
    }

    use super::*;
    use crate::actions::tests::{Recorder, block_on};
    use serde_json::json;

    #[test]
    fn a_mail_as_file_gets_eml() {
        let rfc = "message/rfc822";
        assert_eq!(file_name("attachment-2", rfc), "attachment-2.eml");
        assert_eq!(file_name("Re: plan v1.2", "Message/RFC822; charset=x"), "Re: plan v1.2.eml");
        assert_eq!(file_name("old.EML", rfc), "old.EML");
        assert_eq!(file_name("intl", "message/global"), "intl.eml");
        assert_eq!(file_name("  ", rfc), "attached mail.eml");
        assert_eq!(file_name("report", "application/pdf"), "report");
        let list = parse_list(&json!({"value": [
            {"Id": "a", "Name": "attachment-2", "ContentType": "message/rfc822", "Size": 193000},
            {"Id": "b", "Name": "Meeting", "ContentType": "message/rfc822",
             "@odata.type": "#Microsoft.OutlookServices.ItemAttachment"},
        ]}));
        assert_eq!(list[0].name, "attachment-2.eml");
        assert!(risky_reason(&list[0].name).is_none());
        // an attached item keeps its own name, it is fetched as .eml anyway
        assert_eq!(list[1].name, "Meeting");
    }

    #[test]
    fn list_and_download() {
        let v = json!({"value": [
            {"@odata.type": "#Microsoft.OutlookServices.FileAttachment", "Id": "a1", "Name": "r.pdf", "Size": 10, "IsInline": false},
            {"@odata.type": "#Microsoft.OutlookServices.ItemAttachment", "Id": "a2", "Name": "fw"},
            {"Name": "no id"}
        ]});
        let l = parse_list(&v);
        assert_eq!(l.len(), 2);
        assert!(!l[0].is_item && l[1].is_item);

        let api = Recorder {
            answer: Some(json!({"ContentBytes": "aGk="})),
            ..Default::default()
        };
        assert_eq!(block_on(download(&api, "m", &l[0])).unwrap(), b"hi");
        assert!(block_on(download(&api, "m", &l[1])).is_err());
        let big = AttachmentInfo {
            size: MAX_DOWNLOAD_BYTES + 1,
            ..l[0].clone()
        };
        assert!(block_on(download(&api, "m", &big)).is_err());
    }

    /// a page that hands the ContentBytes back in slices, like the script in session
    struct Slices {
        b64: String,
        calls: std::sync::Mutex<Vec<session::Piece>>,
        /// the total it says, to fake a attachment that changes half way
        lie_after: Option<usize>,
        /// the calls (from 1) where the page forgot the file and says PieceGone
        gone_at: &'static [usize],
    }

    impl MailApi for Slices {
        async fn get_json(&self, _path: &str) -> Result<Value> {
            bail!("not used")
        }

        async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
            let p = req.piece.context("a big one goes in pieces")?;
            let mut calls = self.calls.lock().unwrap();
            calls.push(p);
            if self.gone_at.contains(&calls.len()) {
                return Ok(Some(json!({"PieceGone": true})));
            }
            let total = match self.lie_after {
                Some(n) if calls.len() > n => self.b64.len() + 4,
                _ => self.b64.len(),
            };
            let from = (p.offset as usize).min(self.b64.len());
            let to = (from + p.len as usize).min(self.b64.len());
            Ok(Some(json!({"PieceTotal": total, "PieceData": &self.b64[from..to]})))
        }
    }

    #[test]
    fn a_big_attachment_comes_in_pieces() {
        use base64::Engine as _;
        let bytes: Vec<u8> = (0..(10 * 1024 * 1024 + 7)).map(|i| (i % 251) as u8).collect();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let info = AttachmentInfo {
            id: "a1".into(),
            name: "deck.pptx".into(),
            content_type: String::new(),
            size: bytes.len() as u64,
            inline: false,
            content_id: None,
            is_item: false,
            link: None,
        };
        let api = Slices { b64: b64.clone(), calls: Default::default(), lie_after: None, gone_at: &[] };
        // decoded slice by slice, the same bytes as in one go
        assert_eq!(block_on(download(&api, "m", &info)).unwrap(), bytes);
        let calls = api.calls.lock().unwrap();
        // 14 MB of base64 in slices of 4 MB
        assert_eq!(calls.len(), b64.len().div_ceil(session::MAX_PIECE_CHARS as usize));
        assert!(calls.iter().all(|p| p.offset.is_multiple_of(4) && p.len == session::MAX_PIECE_CHARS));
        drop(calls);

        // the size changed half way: a error, no endless loop and no broken file
        let api = Slices { b64: b64.clone(), calls: Default::default(), lie_after: Some(1), gone_at: &[] };
        assert!(block_on(download(&api, "m", &info)).is_err());

        // a api without pieces (imap) gives the whole one at once
        let api = Recorder {
            answer: Some(json!({"ContentBytes": b64})),
            ..Default::default()
        };
        assert_eq!(block_on(download(&api, "m", &info)).unwrap(), bytes);
        assert!(api.calls.lock().unwrap()[0].piece.is_some());

        // a empty slice before the end stops it
        let api = Recorder {
            answer: Some(json!({"PieceTotal": 100, "PieceData": ""})),
            ..Default::default()
        };
        assert!(block_on(download(&api, "m", &info)).is_err());
    }

    fn big_info(size: u64) -> AttachmentInfo {
        AttachmentInfo {
            id: "a1".into(),
            name: "big.zip".into(),
            content_type: String::new(),
            size,
            inline: false,
            content_id: None,
            is_item: false,
            link: None,
        }
    }

    /// what the download gives when every slice answers `answer`
    fn with_answer(info: &AttachmentInfo, answer: Value) -> Result<Vec<u8>> {
        let api = Recorder { answer: Some(answer), ..Default::default() };
        block_on(download(&api, "m", info))
    }

    #[test]
    fn a_slice_that_does_not_fit_stops_the_download() {
        let max = session::MAX_PIECE_CHARS;
        let info = big_info(10 * 1024 * 1024 + 7);
        // short before the end
        let short = json!({"PieceTotal": max * 2, "PieceData": "AAAA"});
        assert!(with_answer(&info, short).is_err());
        // more then asked
        let long = "A".repeat(max as usize + 4);
        assert!(with_answer(&info, json!({"PieceTotal": max * 3, "PieceData": long})).is_err());
        // more then the global cap, and more then the size of this one allows
        let huge = json!({"PieceTotal": MAX_B64_CHARS + 4, "PieceData": ""});
        let api = Recorder { answer: Some(huge), ..Default::default() };
        let e = block_on(in_pieces(&api, "/api/x", 0)).unwrap_err();
        assert!(format!("{e:#}").contains("bigger"), "{e:#}");
        let over = b64_limit(info.size) + 4;
        let e = with_answer(&info, json!({"PieceTotal": over, "PieceData": "AAAA"})).unwrap_err();
        assert!(format!("{e:#}").contains("bigger"), "{e:#}");
        assert_eq!(b64_limit(0), MAX_B64_CHARS);
        assert!(b64_limit(info.size) < MAX_B64_CHARS);
    }

    #[test]
    fn a_lost_file_starts_over_once() {
        use base64::Engine as _;
        let bytes: Vec<u8> = (0..(9 * 1024 * 1024 + 7)).map(|i| (i % 249) as u8).collect();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let info = big_info(bytes.len() as u64);
        // gone at the 2nd slice: from the start again, the file is still whole
        let api = Slices { b64: b64.clone(), calls: Default::default(), lie_after: None, gone_at: &[2] };
        assert_eq!(block_on(download(&api, "m", &info)).unwrap(), bytes);
        let offsets: Vec<u64> = api.calls.lock().unwrap().iter().map(|p| p.offset).collect();
        let max = session::MAX_PIECE_CHARS;
        assert_eq!(offsets, [0, max, 0, max, 2 * max, 3 * max]);
        // gone twice: a error, no endless loop
        let api = Slices { b64, calls: Default::default(), lie_after: None, gone_at: &[2, 4] };
        let e = block_on(download(&api, "m", &info)).unwrap_err();
        assert!(format!("{e:#}").contains("twice"), "{e:#}");
    }

    /// a session where the page aborts the slice
    struct Slow;

    impl MailApi for Slow {
        async fn get_json(&self, _path: &str) -> Result<Value> {
            bail!("not used")
        }

        async fn request(&self, _req: FetchRequest) -> Result<Option<Value>> {
            bail!("fetch in page failed: AbortError: signal is aborted without reason")
        }
    }

    #[test]
    fn a_slow_link_says_so() {
        let e = block_on(download(&Slow, "m", &big_info(8 * 1024 * 1024))).unwrap_err();
        assert!(format!("{e:#}").contains("too slow"), "{e:#}");
        // a other error stays itself
        let e = anyhow::anyhow!("/api/x gave http 404: nope");
        assert!(!too_slow(&e));
        assert!(too_slow(&anyhow::anyhow!("Runtime.evaluate timed out")));
    }

    #[test]
    fn the_reader_pictures_come_back_for_a_reply_last_few_only() {
        let pic = |cid: &str| InlineFile {
            cid: cid.into(),
            name: "logo.png".into(),
            content_type: "image/png".into(),
            bytes: vec![1, 2, 3],
        };
        remember_pictures("me", "keep-a", &[], &[pic("c1")]);
        let (list, pics) = recall_pictures("me", "keep-a").unwrap();
        assert!(list.is_empty());
        assert_eq!(pics, vec![("c1".to_owned(), vec![1, 2, 3])]);
        // the same id in an other account is an other mail
        assert!(recall_pictures("you", "keep-a").is_none());
        // a newer fetch of the same mail replaces the old one
        remember_pictures("me", "keep-a", &[], &[pic("c2")]);
        assert_eq!(recall_pictures("me", "keep-a").unwrap().1[0].0, "c2");
        for i in 0..RECENT_MAILS {
            remember_pictures("me", &format!("keep-other-{i}"), &[], &[]);
        }
        assert!(recall_pictures("me", "keep-a").is_none());
        assert!(recall_pictures("me", "never-seen").is_none());
    }

    #[test]
    fn a_name_that_is_cut_to_a_program_is_risky() {
        let name = format!("{}.exe.{}pdf", "a".repeat(MAX_NAME_BYTES - 4), " ".repeat(20));
        assert!(safe_file_name(&name).ends_with(".exe"));
        assert!(is_risky_file(&name));
        assert!(!is_risky_file(&format!("{}.pdf", "a".repeat(300))));
    }

    #[test]
    fn risky_files_get_a_plain_reason() {
        for ok in ["report.pdf", "Plan.DOCX", "old.doc", "sheet.xls", "deck.ppt", "a.b.txt"] {
            assert_eq!(risky_reason(ok), None, "{ok}");
            assert!(!is_risky_file(ok), "{ok}");
            assert!(risky_notice(ok).is_none(), "{ok}");
        }
        let cases = [
            ("setup.exe", "Programs and scripts can harm your computer"),
            ("run.SH", "Programs and scripts can harm your computer"),
            ("invoice.pdf.exe", "Programs and scripts can harm your computer"),
            ("a.desktop", "Programs and scripts can harm your computer"),
            ("page.html", "Web pages can run scripts in your browser"),
            ("page.HTM", "Web pages can run scripts in your browser"),
            ("logo.svg", "Web pages can run scripts in your browser"),
            ("data.xml", "Web pages can run scripts in your browser"),
            ("macro.xlsm", "This file can hold macros"),
            ("letter.docm", "This file can hold macros"),
            ("deck.pptm", "This file can hold macros"),
            ("note.rtf", "Rich text files can hold hidden objects"),
            ("fwd.msg", "Outlook item files can hold hidden files"),
            ("disk.iso", "Disk images can hide programs"),
            ("noext", "Unknown file type"),
            ("trailing.", "Unknown file type"),
            ("thing.weird", "Unknown file type"),
        ];
        for (name, why) in cases {
            assert_eq!(risky_reason(name), Some(why), "{name}");
            // the old check and the reason never disagree
            assert!(is_risky_file(name), "{name}");
        }
        assert_eq!(
            risky_notice("setup.exe").unwrap(),
            "setup.exe was not opened: Programs and scripts can harm your computer. \
             Save it and open it yourself if you trust it."
        );
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_file_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_file_name("invoice\u{202e}fdp.exe"), "invoice_fdp.exe");
        assert_eq!(safe_file_name("com1"), "_com1");
        assert_eq!(safe_file_name(".."), "attachment");
        assert_eq!(safe_file_name("x. "), "x");
        assert_eq!(safe_file_name("con .txt"), "_con .txt");
        let long = format!("{}.pdf", "é".repeat(300));
        let s = safe_file_name(&long);
        assert!(s.len() <= MAX_NAME_BYTES && s.ends_with(".pdf"));
    }

    #[test]
    fn a_attached_event_as_icalendar_goes_as_ics() {
        let ics = "\r\n BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n";
        assert_eq!(item_file_kind("Team lunch", ics), ("Team lunch.ics".to_owned(), "text/calendar"));
        assert_eq!(item_file_kind("x.ics", "begin:vcalendar").0, "x.ics");
        assert_eq!(item_file_kind("", ics).0, "event.ics");
        let mail = "From: a@example.com\r\nSubject: hi\r\n\r\nBEGIN:VCALENDAR";
        assert_eq!(item_file_kind("Notes", mail), ("Notes.eml".to_owned(), "message/rfc822"));
    }

    #[test]
    fn an_attached_item_goes_as_eml() {
        assert_eq!(eml_name("Meeting notes"), "Meeting notes.eml");
        assert_eq!(eml_name("attachment-2"), "attachment-2.eml");
        assert_eq!(eml_name("old.EML"), "old.EML");
        assert_eq!(eml_name("  "), "attached mail.eml");
    }

    #[test]
    fn save_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let a = save_to(dir.path(), "r.txt", b"1").unwrap();
        let b = save_to(dir.path(), "r.txt", b"2").unwrap();
        assert_ne!(a, b);
        assert!(b.ends_with("r (2).txt"));
        assert_eq!(std::fs::read(&a).unwrap(), b"1");
    }
}
