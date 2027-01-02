// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The context of the variables from what the app knows: the mail that is answered,
//! the account, the address book, the settings.

use std::path::{Path, PathBuf};

use super::{Ctx, Lang, Me, Orig, Person};
use crate::state::Shell;

/// the biggest file {{KM_Cookie="path"}} reads
pub const MAX_COOKIE_FILE: u64 = 256 * 1024;

/// "Ann <ann@x.com>" or "ann@x.com" to a person.
pub fn person_of(entry: &str) -> Person {
    let e = entry.trim();
    match (e.find('<'), e.rfind('>')) {
        (Some(a), Some(b)) if a < b => Person {
            name: e[..a].trim().trim_matches('"').trim().to_owned(),
            addr: e[a + 1..b].trim().to_owned(),
        },
        _ => Person {
            name: String::new(),
            addr: e.to_owned(),
        },
    }
}

/// A text file for {{KM_Cookie}}, only below `home` (your own files), a normal file and
/// small. A link that leads out of home is refused too (the real path is checked).
pub fn read_text_under(home: &Path, path: &str) -> Option<String> {
    let raw = path.trim();
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let p: PathBuf = match raw.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(raw),
    };
    let real = p.canonicalize().ok()?;
    let home = home.canonicalize().ok()?;
    if !real.starts_with(&home) {
        tracing::info!("cookie file outside the home folder refused");
        return None;
    }
    // nothing from a hidden folder or file: .ssh, .gnupg and the key file of the vault
    // live there, a template must not put those in a mail
    let below = real.strip_prefix(&home).ok()?;
    // windows and mac keep them in AppData and Library, not in a dot folder
    let first = below
        .components()
        .next()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase());
    let system = matches!(first.as_deref(), Some(f) if cfg!(windows) && f == "appdata")
        || matches!(first.as_deref(), Some(f) if cfg!(target_os = "macos") && f == "library");
    let hidden = system
        || below
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    if hidden {
        tracing::info!("cookie file in a hidden folder refused");
        return None;
    }
    let meta = std::fs::metadata(&real).ok()?;
    if !meta.is_file() || meta.len() > MAX_COOKIE_FILE {
        return None;
    }
    let bytes = std::fs::read(&real).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf())
}

fn local(unix: i64) -> Option<chrono::NaiveDateTime> {
    chrono::DateTime::from_timestamp(unix, 0).map(|t| t.with_timezone(&chrono::Local).naive_local())
}

/// What the compose window hands over.
pub struct Want<'a> {
    pub account: &'a str,
    /// the mail that is answered or forwarded
    pub orig_id: Option<&'a str>,
    /// the account that one is in
    pub orig_account: &'a str,
    pub to: &'a str,
    pub cc: &'a str,
    pub subject: &'a str,
    pub reply: bool,
    pub clipboard: String,
    /// the template text, for its language
    pub template: &'a str,
}

impl Shell {
    fn me_of(&self, account: &str) -> Me {
        let (name, addr) = if account == self.active_id {
            self.account.clone().unwrap_or_default()
        } else {
            self.others
                .iter()
                .find(|o| o.id == account)
                .map(|o| (o.name.clone(), o.address.clone()))
                .unwrap_or_default()
        };
        let mut me = Me {
            name,
            addr,
            ..Me::default()
        };
        // the org chart of "me" has the job title, company and phone
        if let Some((_, view)) = self.org.cache.get(account).and_then(|c| c.views.get("me")) {
            me.title = view.person.title.clone();
            me.company = view.person.company.clone();
            me.phone = view.person.phones.first().cloned().unwrap_or_default();
        }
        // else the own card in People
        let addr = me.addr.to_ascii_lowercase();
        if let Some(c) = self
            .people
            .list
            .iter()
            .find(|c| !addr.is_empty() && c.emails.iter().any(|e| e.to_ascii_lowercase() == addr))
        {
            if me.title.is_empty() {
                me.title = c.job_title.clone();
            }
            if me.company.is_empty() {
                me.company = c.company.clone();
            }
            if me.phone.is_empty() {
                me.phone = c.phones.first().map(|p| p.number.clone()).unwrap_or_default();
            }
        }
        me
    }

    fn orig_of(&self, account: &str, id: &str) -> Option<Orig> {
        let store = self.store_of(account)?;
        let (msg, body) = {
            let s = store.lock().ok()?;
            (s.message(id).ok().flatten()?, s.body(id).ok().flatten())
        };
        let attach_names = mail::offline::cached_list(&store, id)
            .or_else(|| {
                (self.selected_message.as_deref() == Some(id)).then(|| self.attachments.clone())
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|a| !a.inline)
            .map(|a| a.name)
            .collect();
        Some(Orig {
            from: Person {
                name: msg.from.clone(),
                addr: msg.from_address.clone(),
            },
            subject: msg.subject.clone(),
            received: local(msg.received),
            text: body.map(|b| b.text).unwrap_or_else(|| msg.preview.clone()),
            attach_names,
            size: msg.size,
        })
    }

    /// Everything the variables of a template get filled with.
    pub(crate) fn tvars_ctx(&self, w: Want<'_>) -> Ctx {
        let st = &self.settings;
        let split = |s: &str| -> Vec<Person> {
            mail::split_addresses(s).iter().map(|e| person_of(e)).collect()
        };
        let book = self
            .people
            .list
            .iter()
            .flat_map(|c| {
                c.emails.iter().map(move |e| {
                    (e.to_ascii_lowercase(), c.given_name.clone(), c.surname.clone())
                })
            })
            .collect();
        let signature = st
            .mail
            .default_signature(w.account, w.reply)
            .map(|s| crate::compose::snippet_html(&s.text))
            .unwrap_or_default();
        let account = self
            .custom_label(w.account)
            .unwrap_or_else(|| self.me_of(w.account).addr);
        let seed = uuid::Uuid::new_v4().as_u128() as u64;
        Ctx {
            now: chrono::Local::now().naive_local(),
            h12: st.regional.time_format == settings::TimeFormat::H12,
            date_style: st.regional.date_style,
            lang: if super::text::guess_lang(w.template) == Lang::Nl {
                Lang::Nl
            } else {
                Lang::En
            },
            orig: w.orig_id.and_then(|id| self.orig_of(w.orig_account, id)),
            to: split(w.to),
            cc: split(w.cc),
            subject: w.subject.to_owned(),
            me: self.me_of(w.account),
            book,
            clipboard: w.clipboard,
            signature,
            signatures: st
                .mail
                .signatures
                .iter()
                .map(|s| (s.name.clone(), crate::compose::snippet_html(&s.text)))
                .collect(),
            templates: st
                .mail
                .templates_for(w.account)
                .into_iter()
                .map(|t| (t.name, t.body))
                .collect(),
            account,
            cookies: st.mail.cookies.clone(),
            read_file: Some(Box::new(|p: &str| read_text_under(&home_dir()?, p))),
            seed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_from_address_fields() {
        assert_eq!(
            person_of("Ann Smith <ann@x.com>"),
            Person {
                name: "Ann Smith".into(),
                addr: "ann@x.com".into()
            }
        );
        assert_eq!(person_of("\"Smith, Ann\" <ann@x.com>").name, "Smith, Ann");
        assert_eq!(person_of(" bob@x.com ").addr, "bob@x.com");
    }

    #[test]
    fn cookie_files_only_from_home() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let inside = home.path().join("quotes.txt");
        std::fs::write(&inside, "a\nb").unwrap();
        let other = outside.path().join("x.txt");
        std::fs::write(&other, "secret").unwrap();
        assert_eq!(
            read_text_under(home.path(), inside.to_str().unwrap()).as_deref(),
            Some("a\nb")
        );
        assert!(read_text_under(home.path(), other.to_str().unwrap()).is_none());
        // a way out with ..
        let sneaky = format!("{}/../{}", home.path().display(), other.display());
        assert!(read_text_under(home.path(), &sneaky).is_none());
        // a folder is no file
        assert!(read_text_under(home.path(), home.path().to_str().unwrap()).is_none());
        // too big
        let big = home.path().join("big.txt");
        std::fs::write(&big, vec![b'x'; MAX_COOKIE_FILE as usize + 1]).unwrap();
        assert!(read_text_under(home.path(), big.to_str().unwrap()).is_none());
        assert!(read_text_under(home.path(), "").is_none());
        // hidden folders and files: keys live there
        std::fs::create_dir(home.path().join(".ssh")).unwrap();
        let key = home.path().join(".ssh/id_x");
        std::fs::write(&key, "k").unwrap();
        assert!(read_text_under(home.path(), key.to_str().unwrap()).is_none());
        let dot = home.path().join(".secret");
        std::fs::write(&dot, "k").unwrap();
        assert!(read_text_under(home.path(), dot.to_str().unwrap()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_home_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("t.txt");
        std::fs::write(&target, "x").unwrap();
        let link = home.path().join("l.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(read_text_under(home.path(), link.to_str().unwrap()).is_none());
    }
}
