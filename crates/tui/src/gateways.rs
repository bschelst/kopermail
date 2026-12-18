// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The gateways of settings.json, the same list the window app has under Settings >
//! Gateway: show them, change them in the editor, set the password (keyring only) and
//! test the connection.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use ratatui::widgets::ListState;
use session::Secret;
use session::remote::{GatewayTarget, parse_fingerprint, proto::valid_user};
use settings::{
    Gateway, LEGACY_GATEWAY_ID, Settings, address_taken, clean_gateway_name, clean_gateways,
    gateway_secret, new_gateway,
};
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedSender;

use crate::accounts::Account;
use crate::engine::Msg;

/// the longest password that is taken, the gateway has its own limit too
const MAX_PASSWORD: usize = 256;

pub struct Screen {
    pub list: Vec<Gateway>,
    pub default: Option<String>,
    pub state: ListState,
    /// gateway id: has a password in the keyring
    pub has_password: HashMap<String, bool>,
    /// gateway id: outcome of the last test
    pub tested: HashMap<String, Result<(), String>>,
    /// typing the password of this gateway, the text is never shown
    pub password: Option<(String, String)>,
    /// d was pressed once on this one, a second d deletes it
    pub delete_armed: Option<String>,
    /// saved to settings.json since the screen opened, the session must restart
    pub changed: bool,
}

impl Screen {
    pub fn open(s: &Settings) -> Self {
        let list = s.general.gateways.clone();
        let has_password = list.iter().map(|g| (g.id.clone(), password_of(&g.id).is_some())).collect();
        let mut state = ListState::default();
        state.select((!list.is_empty()).then_some(0));
        Self {
            list,
            default: s.general.default_gateway.clone(),
            state,
            has_password,
            tested: HashMap::new(),
            password: None,
            delete_armed: None,
            changed: false,
        }
    }

    pub fn selected(&self) -> Option<&Gateway> {
        self.state.selected().and_then(|i| self.list.get(i))
    }

    /// Writes the list in settings.json. The file is read again first, so what the
    /// window app changed elsewhere in it stays.
    pub fn save(&mut self, list: Vec<Gateway>) -> Result<()> {
        let path = settings::default_path()?;
        // strict read: a invalid or busy file is not replaced by defaults with our list
        let mut s = match settings::on_disk::check(&path, None) {
            settings::on_disk::OnDisk::Changed(s, _) => *s,
            settings::on_disk::OnDisk::Same => settings::Settings::default(),
            settings::on_disk::OnDisk::Broken | settings::on_disk::OnDisk::Unreadable => {
                bail!("settings.json is not valid or can not be read, nothing saved")
            }
        };
        let (list, default) = clean_gateways(Gateway::default(), list, self.default.clone());
        s.general.gateways = list.clone();
        s.general.default_gateway = default.clone();
        settings::save(&path, &s).context("cannot write settings.json")?;
        let keep = self.selected().map(|g| g.id.clone());
        self.list = list;
        self.default = default;
        let at = keep
            .and_then(|id| self.list.iter().position(|g| g.id == id))
            .or((!self.list.is_empty()).then_some(0));
        self.state.select(at);
        self.changed = true;
        Ok(())
    }

    /// A new gateway at the end of the list, None when there are five already.
    pub fn added(&self) -> Option<Gateway> {
        new_gateway(&self.list)
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        let list = self.list.iter().filter(|g| g.id != id).cloned().collect();
        self.save(list)?;
        vault::secret_delete(&gateway_secret(id));
        self.has_password.remove(id);
        self.tested.remove(id);
        Ok(())
    }

    /// Puts the account on this gateway, or takes it off when it was there already.
    pub fn toggle_account(&mut self, id: &str, account: &str) -> Result<bool> {
        let on = self
            .list
            .iter()
            .any(|g| g.id == id && g.accounts.iter().any(|a| a == account));
        let to = (!on).then_some(id);
        self.save(settings::with_account_on(&self.list, account, to))?;
        Ok(!on)
    }

    pub fn set_password(&mut self, id: &str, password: &str) -> Result<()> {
        if password.is_empty() || password.chars().count() > MAX_PASSWORD {
            bail!("the password must be 1 to {MAX_PASSWORD} characters");
        }
        vault::secret_set(&gateway_secret(id), password)
            .map_err(|e| anyhow::anyhow!("not in the keyring: {e}"))?;
        self.has_password.insert(id.to_owned(), true);
        self.changed = true;
        Ok(())
    }

    /// Test: address, certificate and password, no browser starts. The keyring is read
    /// here, outside the runtime.
    pub fn test(&mut self, g: &Gateway, rt: &Handle, tx: &UnboundedSender<Msg>) {
        let id = g.id.clone();
        let Some(target) = target_of(g) else {
            self.tested
                .insert(id, Err("fill in address, fingerprint and user first".into()));
            return;
        };
        self.tested.remove(&id);
        let tx = tx.clone();
        rt.spawn(async move {
            let result = session::remote::probe(&target).await.map_err(|e| e.to_string());
            let _ = tx.send(Msg::Probed { gateway: id, result });
        });
    }
}

/// The password of a gateway from the keyring, also under the old name of the first one.
pub fn password_of(id: &str) -> Option<String> {
    vault::secret_get(&gateway_secret(id)).or_else(|| {
        (id == LEGACY_GATEWAY_ID)
            .then(|| vault::secret_get(settings::GATEWAY_SECRET))
            .flatten()
    })
}

pub fn target_of(g: &Gateway) -> Option<GatewayTarget> {
    g.is_set_up().then(|| GatewayTarget {
        address: g.address.trim().to_owned(),
        fingerprint: g.fingerprint.trim().to_owned(),
        user: g.user.trim().to_owned(),
        password: Secret::new(password_of(&g.id).unwrap_or_default()),
        client: String::new(),
        account: String::new(),
    })
}

/// The gateway as text for the editor. The password is never in it.
pub fn form(g: &Gateway, accounts: &[Account]) -> String {
    let mut t = format!(
        "# Gateway {id}. Lines that start with # are skipped.\n\
         # The password is not in here: press p on the gateway screen.\n\
         # fingerprint: run `kopermail-gateway fingerprint` on the gateway machine,\n\
         # or look on the screen of the phone app.\n\
         name: {name}\n\
         address: {address}\n\
         fingerprint: {fp}\n\
         user: {user}\n\
         accounts: {acc}\n\
         #\n\
         # accounts: the ids, with a comma between. The ones there are:\n",
        id = g.id,
        name = g.name,
        address = g.address,
        fp = g.fingerprint,
        user = g.user,
        acc = g.accounts.join(", "),
    );
    for a in accounts {
        t.push_str(&format!("#   {}  ({})\n", a.id, crate::text::one_line(&a.label)));
    }
    t
}

/// Reads the edited form back into `g`, checked like the window app checks it.
pub fn parse_form(text: &str, g: &Gateway, list: &[Gateway], known: &[Account]) -> Result<Gateway> {
    let mut out = g.clone();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            bail!("this line has no colon: {}", crate::text::one_line(line));
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => out.name = clean_gateway_name(value),
            "address" => out.address = value.to_owned(),
            "fingerprint" => out.fingerprint = value.to_owned(),
            "user" => out.user = value.to_owned(),
            "accounts" => {
                out.accounts = value
                    .split(',')
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            other => bail!("unknown line {other:?}"),
        }
    }
    check(&out, list, known)?;
    Ok(out)
}

pub fn check(g: &Gateway, list: &[Gateway], known: &[Account]) -> Result<()> {
    if !g.address.is_empty() {
        let (cleaned, _) = clean_gateways(Gateway::default(), vec![g.clone()], None);
        if cleaned.first().is_none_or(|c| c.address.is_empty()) {
            bail!("the address must be host:port, like 192.168.1.20:9443");
        }
        if address_taken(list, &g.id, &g.address) {
            bail!("an other gateway has this address already");
        }
    }
    if !g.fingerprint.is_empty() && parse_fingerprint(&g.fingerprint).is_none() {
        bail!("the fingerprint is not a sha-256 (64 hex characters, colons may be between)");
    }
    if !g.user.is_empty() && !valid_user(&g.user) {
        bail!("the user may have only lower case letters, digits, dot, dash and underscore");
    }
    if let Some(a) = g.accounts.iter().find(|a| !known.iter().any(|k| k.id == **a)) {
        bail!("there is no account with the id {}", crate::text::one_line(a));
    }
    Ok(())
}

/// For --gateways: the list as text, without passwords.
pub fn report(s: &Settings, accounts: &[Account], settings_file: &Path) -> String {
    let mut t = format!("settings: {}\n", settings_file.display());
    if s.general.gateways.is_empty() {
        t.push_str("no gateways, every account signs in with the browser on this machine\n");
    }
    for g in &s.general.gateways {
        let default = if s.general.default_gateway.as_deref() == Some(g.id.as_str()) {
            "  (default for new accounts)"
        } else {
            ""
        };
        let names: Vec<String> = g
            .accounts
            .iter()
            .map(|id| match accounts.iter().find(|a| a.id == *id) {
                Some(a) => format!("{id} ({})", crate::text::one_line(&a.label)),
                None => format!("{id} (unknown account)"),
            })
            .collect();
        let show = |v: &str| if v.trim().is_empty() { "-".to_owned() } else { crate::text::one_line(v) };
        t.push_str(&format!(
            "\n{} {}{default}\n  address      {}\n  user         {}\n  fingerprint  {}\n  password     {}\n  set up       {}\n  accounts     {}\n",
            g.id,
            show(&g.name),
            show(&g.address),
            show(&g.user),
            show(&g.fingerprint),
            if password_of(&g.id).is_some() { "in the keyring" } else { "missing" },
            if g.is_set_up() { "yes" } else { "no (address, fingerprint and user needed)" },
            if names.is_empty() { "-".to_owned() } else { names.join(", ") },
        ));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acc(id: &str) -> Account {
        let mut a = crate::accounts::demo();
        a.id = id.into();
        a
    }

    fn gw(id: &str, address: &str) -> Gateway {
        Gateway {
            id: id.into(),
            address: address.into(),
            ..Gateway::default()
        }
    }

    #[test]
    fn the_form_comes_back_as_it_was_written() {
        let g = gw("gw1", "");
        let known = [acc("primary")];
        let text = form(&g, &known)
            .replace("address: \n", "address: phone.lan:9443\n")
            .replace("user: \n", "user: anna\n")
            .replace("accounts: \n", "accounts: primary\n");
        let out = parse_form(&text, &g, std::slice::from_ref(&g), &known).unwrap();
        assert_eq!(out.address, "phone.lan:9443");
        assert_eq!(out.user, "anna");
        assert_eq!(out.accounts, vec!["primary"]);
    }

    #[test]
    fn bad_values_are_refused() {
        let g = gw("gw1", "");
        let known = [acc("primary")];
        let list = [g.clone(), gw("gw2", "phone.lan:9443")];
        assert!(parse_form("address: no-port", &g, &list, &known).is_err());
        assert!(parse_form("address: phone.lan:9443", &g, &list, &known).is_err());
        assert!(parse_form("fingerprint: abc", &g, &list, &known).is_err());
        assert!(parse_form("user: Anna Vos", &g, &list, &known).is_err());
        assert!(parse_form("accounts: nobody", &g, &list, &known).is_err());
        assert!(parse_form("colour: red", &g, &list, &known).is_err());
    }
}
