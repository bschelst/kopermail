// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The parts of a restore that never come from the backup as they are. A backup is a
//! file from anywhere: a gateway or assistant with the id of one here would get the
//! password of here sent to a other host, and assistant commands run programs. So the
//! gateways, assistants and commands of here stay, the browser, proxy, download folder
//! and Google client id too, like the meeting program, what other programs may read of
//! the mail and the translation service. Only new gateways and chat assistants come in, and only
//! when this keyring has no password for their id.

use std::collections::HashSet;

use settings::{
    GATEWAY_SECRET, LEGACY_GATEWAY_ID, MAX_GATEWAYS, MAX_TRUSTED_SENDERS, Settings, TranslateProvider, gateway_secret,
};

/// sanitized() keeps this many assistants, more are dropped anyway
const MAX_PROFILES: usize = 20;

/// What the guard did, for the confirm text.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Guarded {
    /// shown names of the gateways that come in
    pub new_gateways: Vec<String>,
    /// names of the chat assistants that come in
    pub new_assistants: Vec<String>,
    /// gateways and assistants of the backup left out: same id as here, a password
    /// here for that id, or no room
    pub left_out: usize,
    /// command line assistants of the backup, never restored (they run a program)
    pub program_assistants: usize,
    /// assistant commands of the backup, never restored (they run a program)
    pub commands: usize,
    /// trusted senders added to the ones of here
    pub new_trusted: usize,
    /// new senders let in by the backup, added to the ones of here
    pub new_let_in: usize,
    /// addresses that get a copy of all mail of a new account
    pub new_copies: Vec<String>,
    /// accounts of here (or the first one) with other copy addresses in the backup, not
    /// restored
    pub copies_left_out: usize,
    /// the backup has a other translation service, that is never restored
    pub translate_left_out: bool,
}

/// keyring names of the password of a gateway, the old name too for gw1
fn gateway_names(id: &str) -> Vec<String> {
    let mut out = vec![gateway_secret(id)];
    if id == LEGACY_GATEWAY_ID {
        out.push(GATEWAY_SECRET.to_owned());
    }
    out
}

/// The keyring names a incoming gateway, assistant, account or server would use. The
/// caller looks
/// (off the ui thread) which of them exist here and passes those to `apply`.
pub(crate) fn secret_names(here: &Settings, from: &Settings) -> Vec<String> {
    let mut out: Vec<String> = from
        .general
        .gateways
        .iter()
        .filter(|g| !here.general.gateways.iter().any(|x| x.id == g.id))
        .flat_map(|g| gateway_names(&g.id))
        .collect();
    out.extend(
        from.agents
            .profiles
            .iter()
            .filter(|p| !here.agents.profiles.iter().any(|x| x.id == p.id))
            .map(|p| agents::assist::key_name(&p.id)),
    );
    // accounts and servers new to here: a password left of a removed one with the
    // same id would go to them
    let new_ids = from
        .accounts
        .iter()
        .filter(|a| !here.accounts.iter().any(|x| x.id == a.id))
        .map(|a| a.id.as_str())
        .chain(
            from.dav
                .iter()
                .filter(|d| !here.dav.iter().any(|x| x.id == d.id))
                .map(|d| d.id.as_str()),
        );
    for id in new_ids {
        out.extend(super::id_secret_names(id));
    }
    out
}

/// Put the guarded parts of here back in `out` (the backup), add the new gateways and
/// chat assistants. `new_accounts` are the account ids this restore adds, `taken` the
/// keyring names of `secret_names` that exist here.
pub(crate) fn apply(
    here: &Settings,
    from: &Settings,
    out: &mut Settings,
    new_accounts: &HashSet<String>,
    taken: &HashSet<String>,
) -> Guarded {
    let mut g = Guarded::default();
    out.general.gateways = gateways(here, from, new_accounts, taken, &mut g);
    out.general.default_gateway = here.general.default_gateway.clone();
    out.agents.profiles = profiles(here, from, taken, &mut g);
    out.agents.chosen = here.agents.chosen.clone();
    // never from a file, they are programs
    out.agents.commands = here.agents.commands.clone();
    g.commands = from
        .agents
        .commands
        .iter()
        .filter(|c| !here.agents.commands.contains(c))
        .count();
    out.general.browser = here.general.browser.clone();
    out.general.proxy_mode = here.general.proxy_mode;
    out.general.proxy_url = here.general.proxy_url.clone();
    out.mail.download_dir = here.mail.download_dir.clone();
    out.google.client_id = here.google.client_id.clone();
    // a program that is started, `teams_meetings` alone only picks the one of here
    out.general.teams_program = here.general.teams_program.clone();
    // the clients of here keep their token, a file can not give them more folders
    out.mcp = here.mcp.clone();
    // the service gets the text of mails and a key of this keyring: chosen by hand, only
    // the language comes from the backup
    let target = std::mem::take(&mut out.translate.target);
    out.translate = settings::Translate { target, ..here.translate.clone() };
    g.translate_left_out = from.translate.provider != TranslateProvider::Off
        && (from.translate.provider != here.translate.provider || from.translate.libre_url != here.translate.libre_url);
    out.mail.auto_copies = copies(here, from, new_accounts, &mut g);
    (out.mail.trusted_senders, g.new_trusted) = added(&here.mail.trusted_senders, &from.mail.trusted_senders);
    (out.mail.let_in, g.new_let_in) = added(&here.mail.let_in, &from.mail.let_in);
    // never from a file: a made backup could hide the warning for a faked sender
    out.mail.verified_senders = here.mail.verified_senders.clone();
    g
}

fn gateways(
    here: &Settings,
    from: &Settings,
    new_accounts: &HashSet<String>,
    taken: &HashSet<String>,
    g: &mut Guarded,
) -> Vec<settings::Gateway> {
    let mut list = here.general.gateways.clone();
    let mut placed: HashSet<String> = list.iter().flat_map(|x| x.accounts.clone()).collect();
    for gw in &from.general.gateways {
        if let Some(mine) = list.iter().find(|x| x.id == gw.id) {
            // the same one as here is no news, a other one with this id is left out
            if mine != gw {
                g.left_out += 1;
            }
            continue;
        }
        let has_pw = gateway_names(&gw.id).iter().any(|n| taken.contains(n));
        if has_pw || list.len() >= MAX_GATEWAYS {
            g.left_out += 1;
            continue;
        }
        // only accounts of this restore, a account of here is never moved on it
        let accounts = gw
            .accounts
            .iter()
            .filter(|a| new_accounts.contains(*a) && placed.insert((*a).clone()))
            .cloned()
            .collect();
        g.new_gateways.push(gw.shown_name());
        list.push(settings::Gateway {
            accounts,
            ..gw.clone()
        });
    }
    list
}

fn profiles(
    here: &Settings,
    from: &Settings,
    taken: &HashSet<String>,
    g: &mut Guarded,
) -> Vec<agents::AgentProfile> {
    let mut list = here.agents.profiles.clone();
    for p in &from.agents.profiles {
        if let Some(mine) = list.iter().find(|x| x.id == p.id) {
            if mine != p {
                g.left_out += 1;
            }
            continue;
        }
        if p.is_command() {
            g.program_assistants += 1;
            continue;
        }
        if taken.contains(&agents::assist::key_name(&p.id)) || list.len() >= MAX_PROFILES {
            g.left_out += 1;
            continue;
        }
        g.new_assistants.push(p.name.clone());
        list.push(p.clone());
    }
    list
}

/// the ones of here, then the ones of the backup that are not in yet
fn added(here: &[String], from: &[String]) -> (Vec<String>, usize) {
    let mut list = here.to_vec();
    for a in from {
        if list.len() >= MAX_TRUSTED_SENDERS {
            break;
        }
        if !list.iter().any(|x| x.eq_ignore_ascii_case(a)) {
            list.push(a.clone());
        }
    }
    let new = list.len() - here.len();
    (list, new)
}

/// Every mail of an account goes to these too: a file can not set them for an account
/// of here, and the ones of a new account are in the confirm text
fn copies(
    here: &Settings,
    from: &Settings,
    new_accounts: &HashSet<String>,
    g: &mut Guarded,
) -> std::collections::BTreeMap<String, settings::AutoCopies> {
    let mut map = here.mail.auto_copies.clone();
    for (id, c) in &from.mail.auto_copies {
        if c.is_empty() || map.get(id) == Some(c) {
            continue;
        }
        if new_accounts.contains(id) {
            g.new_copies.extend(c.cc.iter().chain(&c.bcc).cloned());
            map.insert(id.clone(), c.clone());
        } else {
            g.copies_left_out += 1;
        }
    }
    map
}

/// The lines of the confirm text about the guarded parts.
pub(crate) fn text(g: &Guarded) -> String {
    let mut t = String::new();
    if !g.new_gateways.is_empty() {
        t.push_str(&format!(" New gateway(s): {}.", g.new_gateways.join(", ")));
    }
    if !g.new_assistants.is_empty() {
        t.push_str(&format!(
            " New assistant(s): {}.",
            g.new_assistants.join(", ")
        ));
    }
    if g.left_out > 0 {
        t.push_str(&format!(
            " {} gateway(s) or assistant(s) of the backup left out, the ones of here stay.",
            g.left_out
        ));
    }
    if g.program_assistants > 0 {
        t.push_str(&format!(
            " Not restored: {} command line assistant(s) (they run programs, add them by hand).",
            g.program_assistants
        ));
    }
    if g.commands > 0 {
        t.push_str(&format!(
            " Not restored: {} assistant commands (they run programs, add them by hand).",
            g.commands
        ));
    }
    if g.new_trusted > 0 {
        t.push_str(&format!(" {} trusted sender(s) added.", g.new_trusted));
    }
    if g.new_let_in > 0 {
        t.push_str(&format!(
            " {} new sender(s) let in, the junk filter of this computer skips them too.",
            g.new_let_in
        ));
    }
    if !g.new_copies.is_empty() {
        t.push_str(&format!(
            " All mail of the new account(s) also goes to: {}.",
            g.new_copies.join(", ")
        ));
    }
    if g.translate_left_out {
        t.push_str(" Not restored: the translation service, choose it by hand.");
    }
    if g.copies_left_out > 0 {
        t.push_str(&format!(
            " Not restored: the always-copy addresses of {} account(s), set them by hand.",
            g.copies_left_out
        ));
    }
    t
}
