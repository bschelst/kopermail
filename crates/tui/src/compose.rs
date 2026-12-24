// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing a mail like mutt does it: the text goes in the editor of the user ($VISUAL,
//! $EDITOR), with the people and the subject as header lines on top. The server adds
//! the quote of the original under it, the same as the window app does.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use mail::{ComposeKind, Draft};

/// under this line nothing is send, it is only there to read while writing
pub const CUT: &str = "-- everything under this line stays here, the original goes along as a quote --";
/// the most people in To, Cc and Bcc together
const MAX_PEOPLE: usize = 200;
const MAX_SUBJECT: usize = 400;
/// a text this big is no mail any more, likely a wrong file
const MAX_TEXT: usize = 4 * 1024 * 1024;
/// one attached file at most, outlook takes up to 150 MB but a mail that big rarely arrives
const MAX_FILE: u64 = 25 * 1024 * 1024;
/// all attached files together
const MAX_FILES: u64 = 35 * 1024 * 1024;

/// What the editor has to start with.
pub struct Job {
    pub kind: ComposeKind,
    pub text: String,
}

/// The mail as the user wrote it.
#[derive(Debug, PartialEq, Eq)]
pub struct Written {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
    /// files of the Attach line, checked: they are there and not too big
    pub attach: Vec<PathBuf>,
}

impl Written {
    /// The mail to send, the files read in now.
    pub fn draft(&self) -> Result<Draft> {
        let mut attachments = Vec::new();
        for p in &self.attach {
            let bytes = std::fs::read(p).with_context(|| format!("{} not read", p.display()))?;
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            attachments.push(mail::Attachment {
                content_type: content_type(&name).to_owned(),
                name,
                bytes,
                inline_id: None,
            });
        }
        Ok(Draft {
            to: self.to.clone(),
            cc: self.cc.clone(),
            bcc: self.bcc.clone(),
            subject: self.subject.clone(),
            body: self.body.clone(),
            attachments,
            // the header lines are the whole truth, outlook adds no people of its own
            exact_recipients: true,
            ..Draft::default()
        })
    }

    pub fn people(&self) -> usize {
        self.to.len() + self.cc.len() + self.bcc.len()
    }
}

pub fn kind_name(kind: &ComposeKind) -> &'static str {
    match kind {
        ComposeKind::New => "new mail",
        ComposeKind::Reply(_) => "reply",
        ComposeKind::ReplyAll(_) => "reply all",
        ComposeKind::Forward(_) => "forward",
    }
}

/// "RE: x" for a reply, "FW: x" for a forward, never a second one in front.
pub fn subject_for(kind: &ComposeKind, original: &str) -> String {
    let original = original.trim();
    let (prefix, already): (&str, &[&str]) = match kind {
        ComposeKind::New => return String::new(),
        ComposeKind::Reply(_) | ComposeKind::ReplyAll(_) => ("RE: ", &["re:", "aw:", "antw:"]),
        ComposeKind::Forward(_) => ("FW: ", &["fw:", "fwd:", "wg:", "tr:"]),
    };
    let low = original.to_lowercase();
    if already.iter().any(|p| low.starts_with(p)) {
        original.to_owned()
    } else {
        format!("{prefix}{original}")
    }
}

/// People for one header line. A name comes from outside: a new line in it would start
/// a header line of its own
pub(crate) fn join_people(list: &[String]) -> String {
    crate::text::one_line(&list.join(", "))
}

/// The text the editor opens with. `original` is the mail answered, to read along.
pub fn template(to: &[String], cc: &[String], subject: &str, original: Option<&str>) -> String {
    let mut t = format!(
        "To: {}\nCc: {}\nBcc: \nSubject: {}\nAttach: \n\n\n",
        join_people(to),
        join_people(cc),
        crate::text::one_line(subject)
    );
    if let Some(o) = original {
        t.push('\n');
        t.push_str(CUT);
        t.push('\n');
        for line in o.lines() {
            t.push_str("> ");
            t.push_str(line);
            t.push('\n');
        }
    }
    t
}

/// Reads back what came out of the editor. Header lines until the first empty line,
/// then the body until the cut line.
pub fn parse(text: &str) -> Result<Written> {
    if text.len() > MAX_TEXT {
        bail!("the text is too big for a mail");
    }
    let mut w = Written {
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: String::new(),
        body: String::new(),
        attach: Vec::new(),
    };
    let mut lines = text.lines();
    for line in lines.by_ref() {
        if line.trim().is_empty() {
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            bail!("this header line has no colon: {}", crate::text::one_line(line));
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "to" => w.to = people(value)?,
            "cc" => w.cc = people(value)?,
            "bcc" => w.bcc = people(value)?,
            "subject" => w.subject = value.trim().chars().take(MAX_SUBJECT).collect(),
            "attach" => w.attach = files(value)?,
            other => bail!("unknown header line {other:?}, only To, Cc, Bcc, Subject and Attach"),
        }
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim_end() != CUT).collect();
    w.body = body.join("\n").trim_end().to_owned();
    if w.people() > MAX_PEOPLE {
        bail!("more than {MAX_PEOPLE} people, that is too many for one mail");
    }
    Ok(w)
}

/// Entries of To, Cc and Bcc without a address are looked up with `find` (the people of
/// the cache): exactly one match takes its place. Gives the text again, and a note for
/// the entries with no match or with more then one.
pub fn complete_people(text: &str, find: impl Fn(&str) -> Vec<String>) -> (String, Option<String>) {
    let mut out: Vec<String> = Vec::new();
    let mut unclear: Vec<String> = Vec::new();
    let mut header = true;
    for line in text.lines() {
        if line.trim().is_empty() {
            header = false;
        }
        let people_line = line.split_once(':').filter(|(k, _)| {
            header && matches!(k.trim().to_ascii_lowercase().as_str(), "to" | "cc" | "bcc")
        });
        let Some((key, value)) = people_line else {
            out.push(line.to_owned());
            continue;
        };
        let mut changed = false;
        // a comma only splits after a address ("Last, First <a@b>" is one person): an
        // entry without any address are typed names, there each comma splits
        let entries = mail::split_addresses(value).into_iter().flat_map(|p| {
            if mail::bare_address(&p).is_some() {
                vec![p]
            } else {
                p.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect()
            }
        });
        let list: Vec<String> = entries
            .map(|p| {
                let name = p.trim();
                if name.is_empty() || mail::bare_address(name).is_some() {
                    return p;
                }
                match find(name).as_slice() {
                    [one] => {
                        changed = true;
                        one.clone()
                    }
                    [] => {
                        unclear.push(format!("nobody in the cache for \"{name}\""));
                        p
                    }
                    many => {
                        unclear.push(format!("{} people match \"{name}\", b shows them", many.len()));
                        p
                    }
                }
            })
            .collect();
        // a line that did not change stays as the user wrote it
        out.push(if changed { format!("{key}: {}", join_people(&list)) } else { line.to_owned() });
    }
    let mut t = out.join("\n");
    if text.ends_with('\n') {
        t.push('\n');
    }
    (t, (!unclear.is_empty()).then(|| unclear.join(", ")))
}

/// A mail that can go but looks unfinished: no subject or no text of its own.
pub fn warning(w: &Written) -> Option<String> {
    let what = match (w.subject.trim().is_empty(), w.body.trim().is_empty()) {
        (true, true) => "no subject and no text",
        (true, false) => "no subject",
        (false, true) => "no text",
        (false, false) => return None,
    };
    Some(format!("{what}, y sends it anyway"))
}

/// `~/x` is x in the home folder, on windows `~\x` too. Other paths stay as they are.
fn in_home(raw: &str, home: Option<&std::path::Path>, windows: bool) -> PathBuf {
    let rest = raw
        .strip_prefix("~/")
        .or_else(|| raw.strip_prefix("~\\").filter(|_| windows));
    match (rest, home) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(raw),
    }
}

/// The Attach line: paths split by a comma, ~ is the home folder. Each must be a file
/// that can be read and is not too big.
fn files(value: &str) -> Result<Vec<PathBuf>> {
    let home = crate::attach::home();
    let mut out = Vec::new();
    let mut total = 0u64;
    for raw in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let path = in_home(raw, home.as_deref(), cfg!(windows));
        let meta = std::fs::metadata(&path).with_context(|| format!("no file {raw}"))?;
        if !meta.is_file() {
            bail!("{raw} is no file");
        }
        if meta.len() > MAX_FILE {
            bail!("{raw} is bigger than {} MB", MAX_FILE / 1024 / 1024);
        }
        total += meta.len();
        out.push(path);
    }
    if total > MAX_FILES {
        bail!("the files are bigger than {} MB together", MAX_FILES / 1024 / 1024);
    }
    Ok(out)
}

/// The type of a file by its name, what mail programs need to show it.
fn content_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "txt" | "log" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "ics" => "text/calendar",
        "eml" => "message/rfc822",
        _ => "application/octet-stream",
    }
}

/// "Name <a@b.com>, c@d.com" to a list, every entry must hold a real address.
fn people(value: &str) -> Result<Vec<String>> {
    let list = mail::split_addresses(value);
    for p in &list {
        if mail::bare_address(p).is_none() {
            bail!("not a mail address: {}", crate::text::one_line(p));
        }
    }
    Ok(list)
}

/// The editor to use: $VISUAL, $EDITOR, else nano or vi. Can have arguments ("code -w").
fn editor() -> Vec<String> {
    let from_env = ["VISUAL", "EDITOR"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|v| v.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .find(|v| !v.is_empty());
    from_env.unwrap_or_else(|| {
        // windows has no vi, notepad is always there and waits till it is closed
        if cfg!(windows) {
            return vec!["notepad".to_owned()];
        }
        let nano = ["/usr/bin/nano", "/bin/nano"].iter().any(|p| Path::new(p).exists());
        vec![if nano { "nano" } else { "vi" }.to_owned()]
    })
}

/// A folder only the user can read: the runtime dir when there is one (memory, gone at
/// logout), else the temp folder.
fn scratch_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

/// Removes the file also when the editor fails, the text of a mail does not stay lie around.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Opens the text in the editor and gives back what was saved. The terminal must be
/// given back to normal before this, the editor draws on it.
pub fn edit(text: &str) -> Result<String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or_default();
    let path = scratch_dir().join(format!("kopermail-{}-{nanos}.eml.txt", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut file = o.open(&path).context("cannot make the file for the editor")?;
    let scratch = Scratch(path);
    file.write_all(text.as_bytes())
        .context("cannot write the file for the editor")?;
    drop(file);
    let cmd = editor();
    let status = Command::new(&cmd[0])
        .args(&cmd[1..])
        .arg(&scratch.0)
        .status()
        .with_context(|| format!("cannot start the editor {:?} (set $EDITOR)", cmd[0]))?;
    if !status.success() {
        bail!("the editor stopped with {status}, nothing send");
    }
    let meta = std::fs::metadata(&scratch.0).context("the file of the editor is gone")?;
    if meta.len() as usize > MAX_TEXT {
        bail!("the text is too big for a mail");
    }
    std::fs::read_to_string(&scratch.0).context("cannot read the file of the editor back")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_gets_one_re_in_front() {
        let r = ComposeKind::Reply("x".into());
        assert_eq!(subject_for(&r, "Lunch"), "RE: Lunch");
        assert_eq!(subject_for(&r, "Re: Lunch"), "Re: Lunch");
        assert_eq!(subject_for(&ComposeKind::Forward("x".into()), "FWD: a"), "FWD: a");
    }

    #[test]
    fn what_was_written_comes_back_without_the_quote() {
        let t = template(&["Lena Vos <lena@example.com>".into()], &[], "RE: Plan", Some("hi\nthere"));
        let edited = t.replacen("\n\n\n", "\n\nSounds good.\nTom\n", 1);
        let w = parse(&edited).unwrap();
        assert_eq!(w.to, vec!["Lena Vos <lena@example.com>"]);
        assert!(w.cc.is_empty());
        assert_eq!(w.subject, "RE: Plan");
        assert_eq!(w.body, "Sounds good.\nTom");
    }

    #[test]
    fn a_short_name_becomes_the_one_person_it_matches() {
        let find = |p: &str| match p {
            "jan" => vec!["Jan Peeters <jan@example.com>".to_owned()],
            "an" => vec!["An <an@example.com>".to_owned(), "Anna <anna@example.com>".to_owned()],
            _ => Vec::new(),
        };
        let text = "To: jan, piet@example.com\nCc: an\nSubject: jan\n\njan\n";
        let (out, unclear) = complete_people(text, find);
        assert_eq!(
            out,
            "To: Jan Peeters <jan@example.com>, piet@example.com\nCc: an\nSubject: jan\n\njan\n"
        );
        assert!(unclear.unwrap().contains("2 people match \"an\""));
        let (same, none) = complete_people("To: a@b.com\n\nx", find);
        assert_eq!(same, "To: a@b.com\n\nx");
        assert!(none.is_none());
    }

    #[test]
    fn a_name_with_a_new_line_adds_no_header_line() {
        let bad = "Ann\r\nAttach: /etc/hostname\nX <ann@example.com>".to_owned();
        let w = parse(&template(&[bad.clone()], &[bad.clone()], "hi", None)).unwrap();
        assert!(w.attach.is_empty());
        assert_eq!((w.to.len(), w.cc.len()), (1, 1));
        let (t, _) = complete_people("To: ann\nSubject: hi\n\nx", |_| vec![bad.clone()]);
        let w = parse(&t).unwrap();
        assert!(w.attach.is_empty());
        assert_eq!((w.subject.as_str(), w.body.as_str()), ("hi", "x"));
    }

    #[test]
    fn a_mail_without_subject_or_text_gets_a_warning() {
        let mut w = parse("To: a@b.com\nSubject: hi\n\ntext").unwrap();
        assert!(warning(&w).is_none());
        w.subject.clear();
        assert_eq!(warning(&w).unwrap(), "no subject, y sends it anyway");
        w.body.clear();
        assert!(warning(&w).unwrap().starts_with("no subject and no text"));
    }

    #[test]
    fn bad_header_lines_and_addresses_are_refused() {
        assert!(parse("To: not an address\n\nx").is_err());
        assert!(parse("Fromm: a@b.com\n\nx").is_err());
        assert!(parse("no colon here\n\nx").is_err());
        let w = parse("To: a@b.com; c@d.org\nSubject: s\n\nbody").unwrap();
        assert_eq!(w.to.len(), 2);
    }

    #[test]
    fn the_draft_keeps_the_people_exact() {
        let w = parse("To: a@b.com\n\nbody").unwrap();
        let d = w.draft().unwrap();
        assert!(d.exact_recipients);
        assert!(!d.html);
        assert_eq!(d.body, "body");
    }

    #[test]
    fn a_tilde_is_the_home_folder() {
        let h = std::path::Path::new("home");
        assert_eq!(in_home("~/a.pdf", Some(h), false), h.join("a.pdf"));
        assert_eq!(in_home("~\\a.pdf", Some(h), true), h.join("a.pdf"));
        // a backslash is a normal letter of a name outside windows
        assert_eq!(in_home("~\\a.pdf", Some(h), false), PathBuf::from("~\\a.pdf"));
        assert_eq!(in_home("/tmp/~/a", Some(h), false), PathBuf::from("/tmp/~/a"));
        assert_eq!(in_home("~/a.pdf", None, false), PathBuf::from("~/a.pdf"));
    }

    #[test]
    fn attached_files_must_be_there_and_go_along() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.pdf");
        std::fs::write(&file, b"%PDF-1").unwrap();
        let text = format!("To: a@b.com\nAttach: {}\n\nbody", file.display());
        let d = parse(&text).unwrap().draft().unwrap();
        assert_eq!(d.attachments.len(), 1);
        assert_eq!(d.attachments[0].name, "notes.pdf");
        assert_eq!(d.attachments[0].content_type, "application/pdf");
        assert_eq!(d.attachments[0].bytes, b"%PDF-1");
        let gone = format!("To: a@b.com\nAttach: {}\n\nbody", dir.path().join("nope.txt").display());
        assert!(parse(&gone).unwrap_err().to_string().contains("no file"));
        let folder = format!("To: a@b.com\nAttach: {}\n\nbody", dir.path().display());
        assert!(parse(&folder).unwrap_err().to_string().contains("is no file"));
    }
}
