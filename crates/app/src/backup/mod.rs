// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Backup and restore of the settings and the accounts in one json file (.kmbackup):
//! accounts, servers, rules, signatures, templates, auto copies and the rest of the
//! settings. Never the mail cache. Passwords only when the user locks them with a
//! passphrase (see crypt). The screen lock is never in it.

mod crypt;
mod guard;
mod ui;

use lang::tr;
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use settings::{AccountKind, ExtraAccount, MAX_ACCOUNTS, MailAuth, Settings};

pub(crate) use crypt::Sealed;
pub(crate) use guard::{Guarded, secret_names as guarded_names};
use zeroize::Zeroizing;

pub(crate) const KIND: &str = "kopermail-backup";
pub(crate) const VERSION: u32 = 1;
pub(crate) const MAX_FILE: u64 = 20 * 1024 * 1024;
pub(crate) const EXT: &str = "kmbackup";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Backup {
    pub kind: String,
    pub version: u32,
    pub created: String,
    pub settings: Settings,
    /// the passwords and tokens, locked; absent in a backup without them
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Sealed>,
    /// the calendar and contacts "On this computer", by collection url. They have no
    /// server, so the backup is the only other place they are. An older Kopermail
    /// skips the field.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub local_dav: BTreeMap<String, dav::CollState>,
}

/// One keyring secret of the app in a backup. The value is wiped from memory when
/// it is dropped, also the ones the restore filters out.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Secret {
    pub name: String,
    #[serde(serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub value: Zeroizing<String>,
}

// by hand: the value never in a log line
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secret")
            .field("name", &self.name)
            .field("value", &"<hidden>")
            .finish()
    }
}

fn ser_secret<S: Serializer>(v: &Zeroizing<String>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(v)
}

fn de_secret<'de, D: Deserializer<'de>>(d: D) -> Result<Zeroizing<String>, D::Error> {
    String::deserialize(d).map(Zeroizing::new)
}

/// the keyring names a backup may hold and give back, nothing else is ever written
const SECRET_KINDS: [&str; 3] = ["imap-password:", "google-refresh:", "dav-password:"];

/// A name like "imap-password:abc123" with a sane id, else false.
pub(crate) fn allowed_secret(name: &str) -> bool {
    SECRET_KINDS
        .iter()
        .any(|k| name.strip_prefix(k).is_some_and(ExtraAccount::valid_id))
}

/// All keyring names a account or server with this id could have here.
pub(crate) fn id_secret_names(id: &str) -> impl Iterator<Item = String> + '_ {
    SECRET_KINDS.iter().map(move |k| format!("{k}{id}")).filter(|n| allowed_secret(n))
}

/// Has this keyring still a secret for the id (of a account removed before)? A new
/// account with that id would get it, so it does not come in.
fn secret_here(id: &str, taken: &HashSet<String>) -> bool {
    id_secret_names(id).any(|n| taken.contains(&n))
}

/// The keyring names of the secrets the accounts of `s` could have.
pub(crate) fn secret_names(s: &Settings) -> Vec<String> {
    let mut out = Vec::new();
    for a in &s.accounts {
        match &a.kind {
            AccountKind::Imap { auth: MailAuth::Google, .. } => out.push(format!("google-refresh:{}", a.id)),
            AccountKind::Imap { .. } | AccountKind::Pop { .. } => out.push(format!("imap-password:{}", a.id)),
            _ => {}
        }
    }
    out.extend(s.dav.iter().map(|d| format!("dav-password:{}", d.id)));
    out.retain(|n| allowed_secret(n));
    out
}

/// The backup of `s`: all of it except the screen lock.
pub(crate) fn make(s: &Settings, created: &str, secrets: Option<Sealed>) -> Backup {
    let mut settings = s.clone();
    settings.lock = Default::default();
    Backup {
        kind: KIND.into(),
        version: VERSION,
        created: created.chars().take(40).collect(),
        settings,
        secrets,
        local_dav: BTreeMap::new(),
    }
}

/// Where each local collection of a backup goes: (url in the backup, url here). The
/// same account when it came in with the restore, else the local account that was
/// here already (one of the same kind), so a restore never makes a second one.
pub(crate) fn local_targets(merged: &Settings, from: &Settings) -> Vec<(String, String)> {
    let here_local = merged.dav.iter().find(|a| a.local);
    let mut out = Vec::new();
    for a in from.dav.iter().filter(|a| a.local) {
        let same = merged.dav.iter().find(|m| m.local && m.id == a.id);
        let Some(target) = same.or(here_local) else { continue };
        for c in &a.collections {
            if let Some(t) = target.collections.iter().find(|t| t.kind == c.kind) {
                out.push((c.url.clone(), t.url.clone()));
            }
        }
    }
    // a made file can have the same one a thousand times, each one is work
    out.sort_unstable();
    out.dedup();
    out
}

pub(crate) fn to_bytes(b: &Backup) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(b).map_err(|e| tr!("the backup could not be made: {e}", e = e))
}

/// Read a backup file: size, kind and version first, then the settings through the
/// same sanitized() as the settings file.
pub(crate) fn parse(bytes: &[u8]) -> Result<Backup, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(tr!("the file is bigger than {size} MB, no backup of Kopermail", size = MAX_FILE >> 20));
    }
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| tr!("this is no Kopermail backup (no json)").to_string())?;
    if v.get("kind").and_then(|k| k.as_str()) != Some(KIND) {
        return Err(tr!("this is no Kopermail backup").into());
    }
    match v.get("version").and_then(|n| n.as_u64()) {
        Some(n) if n >= 1 && n <= VERSION as u64 => {}
        Some(n) => return Err(tr!("this backup is of version {n}, this Kopermail reads up to version {version}", n = n, version = VERSION)),
        None => return Err(tr!("this backup has no version").into()),
    }
    let mut b: Backup = serde_json::from_value(v).map_err(|e| tr!("the backup is broken: {e}", e = e))?;
    b.settings = b.settings.sanitized();
    b.settings.lock = Default::default();
    Ok(b)
}

/// What a restore would do.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// (id, shown name) of the accounts that come in
    pub new: Vec<(String, String)>,
    /// accounts of the backup that are here already, they stay as they are
    pub known: usize,
    /// left out: more then the app takes
    pub over_cap: usize,
    /// left out: this keyring still has a password for that id (a account removed
    /// before), the new one would get it
    pub old_secret: usize,
    /// (id, name) of the calendar/contacts servers that come in
    pub new_dav: Vec<(String, String)>,
    /// names of the servers that used the password of a mail account of here
    pub dav_password: Vec<String>,
    /// gateways, assistants, commands and trusted senders, see guard
    pub guard: Guarded,
}

fn shown(a: &ExtraAccount) -> String {
    let who = if a.address.is_empty() { &a.name } else { &a.address };
    let kind = match &a.kind {
        AccountKind::Microsoft => tr!("Microsoft 365"),
        AccountKind::Personal => "Outlook.com",
        AccountKind::Imap { .. } => "IMAP",
        AccountKind::Pop { .. } => "POP",
        AccountKind::Shared { .. } => tr!("shared mailbox"),
    };
    format!("{who} ({kind})")
}

fn same(a: &ExtraAccount, b: &ExtraAccount) -> bool {
    a.id == b.id || (!a.address.is_empty() && a.address.eq_ignore_ascii_case(&b.address))
}

/// The settings after a restore: the backup for the settings, the screen lock and the
/// PGP / S/MIME keys of here (those live in this keyring), and the accounts merged:
/// every account of here stays as it is, accounts of the backup that are not here come
/// after them. Nothing is ever removed. Gateways, assistants, commands, browser and
/// proxy stay the ones of here (guard). `taken`: the names of guarded_names() that
/// are in the keyring here.
pub(crate) fn merge(here: &Settings, from: &Settings, taken: &HashSet<String>) -> (Settings, Plan) {
    let mut plan = Plan::default();
    let mut out = from.clone();
    out.lock = here.lock.clone();
    out.pgp = here.pgp.clone();
    out.smime = here.smime.clone();
    let mut accounts = here.accounts.clone();
    for a in &from.accounts {
        // the first account is not in the list, its id is always taken
        if a.id == crate::accounts::PRIMARY || accounts.iter().any(|b| same(a, b)) {
            plan.known += 1;
        } else if secret_here(&a.id, taken) {
            plan.old_secret += 1;
        } else if accounts.len() >= MAX_ACCOUNTS {
            plan.over_cap += 1;
        } else {
            plan.new.push((a.id.clone(), shown(a)));
            accounts.push(a.clone());
        }
    }
    out.accounts = accounts;
    let mut dav = here.dav.clone();
    let local_here = here.dav.iter().any(|x| x.local);
    for d in &from.dav {
        if dav.iter().any(|x| x.id == d.id) {
            continue;
        }
        // one local account at most: its events and contacts go into the one here
        if d.local && local_here {
            continue;
        }
        if secret_here(&d.id, taken) {
            plan.old_secret += 1;
            continue;
        }
        let mut d = d.clone();
        // the password of a mail account of here never goes to a server of the backup,
        // only one that comes in together with its mail account shares the login
        if d.same_login && !plan.new.iter().any(|(id, _)| *id == d.linked) {
            d.same_login = false;
            d.linked.clear();
            plan.dav_password.push(d.name.clone());
        }
        plan.new_dav.push((d.id.clone(), d.name.clone()));
        dav.push(d);
    }
    out.dav = dav;
    let new_ids: HashSet<String> = plan.new.iter().map(|(id, _)| id.clone()).collect();
    plan.guard = guard::apply(here, from, &mut out, &new_ids, taken);
    (out, plan)
}

/// The new accounts that still need a password or a sign-in, as "name: what".
pub(crate) fn still_needed(merged: &Settings, plan: &Plan, restored: &HashSet<String>) -> Vec<String> {
    let mut out: Vec<String> =
        plan.dav_password.iter().map(|n| format!("{n}: {}", tr!("type the password"))).collect();
    for (id, name) in &plan.new {
        let Some(a) = merged.accounts.iter().find(|a| &a.id == id) else { continue };
        let need = match &a.kind {
            AccountKind::Microsoft | AccountKind::Personal => Some(tr!("sign in")),
            AccountKind::Imap { auth: MailAuth::Google, .. } => {
                (!restored.contains(&format!("google-refresh:{id}"))).then_some(tr!("sign in with Google"))
            }
            AccountKind::Imap { .. } | AccountKind::Pop { .. } => {
                (!restored.contains(&format!("imap-password:{id}"))).then_some(tr!("type the password"))
            }
            AccountKind::Shared { .. } => None,
        };
        if let Some(n) = need {
            out.push(format!("{name}: {n}"));
        }
    }
    out
}

/// The text of the confirm dialog.
pub(crate) fn plan_text(plan: &Plan, with_passwords: bool) -> String {
    let mut t = if plan.new.is_empty() {
        tr!("No new accounts in this backup.").to_string()
    } else {
        tr!("{n} new account(s): {names}.", n = plan.new.len(), names = plan.new.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", "))
    };
    if plan.known > 0 {
        t.push_str(&tr!(" {n} account(s) are here already and stay as they are.", n = plan.known));
    }
    if plan.over_cap > 0 {
        t.push_str(&tr!(" {n} left out, the app takes {max} accounts at most.", n = plan.over_cap, max = MAX_ACCOUNTS));
    }
    if !plan.new_dav.is_empty() {
        t.push_str(&tr!(" {n} new calendar/contacts server(s).", n = plan.new_dav.len()));
    }
    if plan.old_secret > 0 {
        t.push_str(&tr!(" {n} account(s) or server(s) left out: this keyring still has a password of a removed account with the same id. Add them by hand.", n = plan.old_secret));
    }
    t.push_str(&guard::text(&plan.guard));
    t.push_str(tr!(" The other settings (mail, rules, signatures, templates, appearance ...) become the ones of the backup. Kept as they are here: the screen lock, the PGP and S/MIME keys, the gateways and assistants of here, the browser, the proxy, the download folder, the Google client id, the meeting program, what other programs may read and the translation service. No account is removed."));
    if with_passwords {
        t.push_str(tr!(" Passwords of the new accounts go into the system keyring."));
    }
    t
}

#[cfg(test)]
mod tests;
