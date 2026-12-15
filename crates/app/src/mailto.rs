// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! An email link (mailto:) from another program opens a new mail. The desktop starts
//! kopermail with the link; when it runs already the link goes over a socket to that
//! one, a second copy would fight over the same browser profile. A link only fills in a
//! new mail, it never sends and never attaches a file.

use gpui::Context;

use crate::state::Shell;

/// a longer link is not from a person
pub(crate) const MAX_LINK: usize = 32 * 1024;
const MAX_PEOPLE: usize = 100;
const MAX_SUBJECT: usize = 500;

/// What a mailto link asks for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Mailto {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
}

/// The mailto link between the arguments of the program.
pub(crate) fn from_args(args: impl Iterator<Item = String>) -> Option<String> {
    args.skip(1).find(|a| parse(a).is_some())
}

/// %41 and the like to text. A + stays a +, in a mailto that is no space.
fn decoded(s: &str) -> String {
    let plus = s.replace('+', "%2B").replace('&', "%26").replace('=', "%3D");
    url::form_urlencoded::parse(plus.as_bytes())
        .next()
        .map(|(k, _)| k.into_owned())
        .unwrap_or_default()
}

/// Without the signs that make a new line or hide something.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || crate::mail_ops::turns_text(c) { ' ' } else { c }).collect::<String>().trim().to_owned()
}

/// The addresses split first, a encoded comma belongs to a name.
fn people(raw: &str) -> Vec<String> {
    raw.split(',').map(|a| one_line(&decoded(a))).filter(|a| a.contains('@')).collect()
}

pub(crate) fn parse(link: &str) -> Option<Mailto> {
    let link = link.trim();
    if link.len() > MAX_LINK || !link.get(..7)?.eq_ignore_ascii_case("mailto:") {
        return None;
    }
    let rest = link[7..].split('#').next().unwrap_or("");
    let (to, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut m = Mailto { to: people(to), ..Mailto::default() };
    for (key, value) in query.split('&').filter_map(|p| p.split_once('=')) {
        match key.to_ascii_lowercase().as_str() {
            "to" => m.to.extend(people(value)),
            "cc" => m.cc.extend(people(value)),
            "bcc" => m.bcc.extend(people(value)),
            "subject" => m.subject = one_line(&decoded(value)).chars().take(MAX_SUBJECT).collect(),
            "body" => {
                m.body = decoded(value)
                    .replace("\r\n", "\n")
                    .chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                    .collect()
            }
            // attach and all others: no, a web page must not put your files in a mail
            _ => {}
        }
    }
    for list in [&mut m.to, &mut m.cc, &mut m.bcc] {
        list.truncate(MAX_PEOPLE);
    }
    Some(m)
}

impl Shell {
    /// A new mail with what the link asks. While locked it waits until you are back.
    pub(crate) fn open_mailto(&mut self, link: &str, cx: &mut Context<Self>) {
        let Some(m) = parse(link) else {
            return;
        };
        if self.lock.locked {
            self.mailto_waits = Some(link.to_owned());
            return;
        }
        let draft = mail::Draft {
            to: m.to,
            cc: m.cc,
            bcc: m.bcc,
            subject: m.subject,
            body: m.body,
            ..mail::Draft::default()
        };
        let account = self.active_id.clone();
        self.open_compose_signed(account, draft, cx);
    }

    /// The link that came while the app was locked.
    pub(crate) fn open_waiting_mailto(&mut self, cx: &mut Context<Self>) {
        if let Some(link) = self.mailto_waits.take() {
            self.open_mailto(&link, cx);
        }
    }
}

/// Give the link to the copy that runs already. False: there is none.
#[cfg(target_os = "linux")]
pub(crate) fn hand_over(link: &str) -> bool {
    use std::io::{Read as _, Write as _};
    let Some(path) = socket_path() else {
        return false;
    };
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(path) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(WAIT));
    let _ = s.set_write_timeout(Some(WAIT));
    let mut ok = [0u8; 2];
    s.write_all(link.as_bytes()).is_ok()
        && s.shutdown(std::net::Shutdown::Write).is_ok()
        && s.read_exact(&mut ok).is_ok()
        && &ok == b"ok"
}

#[cfg(target_os = "linux")]
const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// In the runtime folder of the user, nobody else can get in there.
#[cfg(target_os = "linux")]
fn socket_path() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    // in a flatpak only this folder is the same for two starts
    let dir = match std::env::var("FLATPAK_ID") {
        Ok(id) if !id.contains('/') => dir.join("app").join(id),
        _ => dir,
    };
    private_dir(&dir).then(|| dir.join("kopermail.sock"))
}

/// Only a folder of us that nobody else can open, else no socket at all.
#[cfg(target_os = "linux")]
fn private_dir(dir: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    // SAFETY: getuid has no arguments and can not fail
    let me = unsafe { libc::getuid() };
    let ok = meta.is_dir() && meta.uid() == me && meta.mode() & 0o077 == 0;
    if !ok {
        tracing::warn!("{} is not private, no socket for email links", dir.display());
    }
    ok
}

/// Links that wait for the window, more than this from other starts are dropped.
#[cfg(target_os = "linux")]
const MAX_WAITING_LINKS: usize = 16;

/// Links from other starts of the program, None when that can not be.
#[cfg(target_os = "linux")]
pub(crate) fn listen() -> Option<tokio::sync::mpsc::Receiver<String>> {
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::{UnixListener, UnixStream};
    let path = socket_path()?;
    if UnixStream::connect(&path).is_ok() {
        tracing::info!("email links go to the kopermail that runs already");
        return None;
    }
    // left over of a copy that was killed
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)
        .inspect_err(|e| tracing::warn!("no socket for email links: {e}"))
        .ok()?;
    if let Err(e) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
        tracing::warn!("socket for email links not made private, closed again: {e}");
        let _ = std::fs::remove_file(&path);
        return None;
    }
    let (tx, rx) = tokio::sync::mpsc::channel(MAX_WAITING_LINKS);
    std::thread::Builder::new()
        .name("mailto".into())
        .spawn(move || {
            for mut s in listener.incoming().flatten() {
                let Some(link) = read_link(&mut s) else { continue };
                match tx.try_send(link) {
                    Ok(()) => {}
                    // a flood of links, the rest is dropped
                    Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                        tracing::warn!("too many email links at once, one dropped");
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => return,
                }
            }
        })
        .inspect_err(|e| tracing::warn!("no thread for email links: {e}"))
        .ok()?;
    Some(rx)
}

#[cfg(target_os = "linux")]
fn read_link(s: &mut std::os::unix::net::UnixStream) -> Option<String> {
    use std::io::{Read as _, Write as _};
    s.set_read_timeout(Some(WAIT)).ok()?;
    s.set_write_timeout(Some(WAIT)).ok()?;
    let mut text = String::new();
    s.take(MAX_LINK as u64 + 1).read_to_string(&mut text).ok()?;
    if !link_ok(&text) {
        return None;
    }
    s.write_all(b"ok").ok()?;
    Some(text)
}

/// What the system opens with us (macOS): a mailto link as it is, a file uri of an
/// .eml as "eml:" and its path. Anything else is not for us.
pub(crate) fn link_of_url(url: &str) -> Option<String> {
    if parse(url).is_some() {
        return Some(url.to_owned());
    }
    let path = crate::eml_open::path_of_uri(url)?;
    crate::eml_open::eml_path_ok(&path).then(|| crate::eml_open::link_of(&path))
}

/// a mailto link, or an .eml file the desktop gave to a second copy
pub(crate) fn link_ok(text: &str) -> bool {
    parse(text).is_some() || crate::eml_open::path_of_link(text).is_some()
}

// windows and macOS: no runtime folder for a socket, a private folder of files
#[cfg(not(target_os = "linux"))]
pub(crate) use crate::mailto_inbox::{hand_over, listen};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_link() {
        let m = parse("MAILTO:ann@example.com,bob%40example.com?cc=c@x.org&Subject=Hi%20there%20%26%20you&body=a%0D%0Ab+c").unwrap();
        assert_eq!(m.to, ["ann@example.com", "bob@example.com"]);
        assert_eq!(m.cc, ["c@x.org"]);
        assert_eq!(m.subject, "Hi there & you");
        assert_eq!(m.body, "a\nb+c");
    }

    #[test]
    fn plus_and_names_stay() {
        assert_eq!(parse("mailto:ann+list@example.com").unwrap().to, ["ann+list@example.com"]);
        let m = parse("mailto:%22Peeters%2C%20Ann%22%20%3Ca@x.org%3E").unwrap();
        assert_eq!(m.to, ["\"Peeters, Ann\" <a@x.org>"]);
    }

    #[test]
    fn nothing_hidden_comes_in() {
        let m = parse("mailto:a@x.org?subject=x%0D%0ABcc:%20evil@x.org&attach=/etc/passwd&attachment=y").unwrap();
        assert!(!m.subject.contains(['\n', '\r']));
        assert!(m.bcc.is_empty() && m.body.is_empty());
    }

    #[test]
    fn other_things_are_no_link() {
        for bad in ["", "mail", "mailto", "http://x", "--demo", "é€é€é€é€"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&format!("mailto:{}@x", "a".repeat(MAX_LINK))), None);
        // an empty one is a new mail
        assert_eq!(parse("mailto:"), Some(Mailto::default()));
        let args = ["kopermail", "--demo", "mailto:a@x.org"].map(str::to_owned);
        assert_eq!(from_args(args.into_iter()).as_deref(), Some("mailto:a@x.org"));
    }
}
