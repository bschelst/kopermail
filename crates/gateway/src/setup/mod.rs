// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The setup wizard: the steps, their checks and their texts. The window on windows
//! (tray/win) and `kopermail-gateway setup` in a terminal both drive this one model,
//! and the end goes through the same init and user add as the cli.

pub mod apply;
pub mod text;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use anyhow::Result;
use session::BrowserKind;

use crate::config::{Config, Paths};
use apply::UserMode;

pub const DEFAULT_PORT: u16 = 9443;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Address,
    Port,
    User,
    Browser,
    Summary,
}

impl Step {
    pub const ALL: [Step; 6] = [
        Step::Welcome,
        Step::Address,
        Step::Port,
        Step::User,
        Step::Browser,
        Step::Summary,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    pub fn title(self) -> &'static str {
        match self {
            Step::Welcome => "Welcome",
            Step::Address => "Who may connect",
            Step::Port => "Port",
            Step::User => "Gateway user",
            Step::Browser => "Browser check",
            Step::Summary => "Done: enter this in Kopermail",
        }
    }
}

pub const WELCOME: &str = "kopermail-gateway runs the Outlook sign-in and session browser on this \
machine for a Kopermail on another computer. Your company sees this (managed) machine sign in, \
so Conditional Access lets the session in.\n\nThis setup asks where Kopermail connects from, \
the port, a user and password for Kopermail, and checks the browser. At the end it shows what \
to type in Kopermail under Settings > Gateway. Nothing is changed before the last step.";

pub const REMOTE_WARNING: &str = "Listening on the network lets other machines reach the \
gateway. Only a user with the password gets in, but use the host-only network of a VM or a \
trusted network, never a public one.";

/// The answers so far. Plain strings, the same as the edit fields hold them.
#[derive(Debug, Clone)]
pub struct Wizard {
    pub step: Step,
    /// listen on the network in stead of only this machine
    pub network: bool,
    pub ip: String,
    /// the explicit opt in for the network (allow_remote)
    pub allow_remote: bool,
    pub port: String,
    pub user: String,
    pub password: String,
    pub again: String,
    /// the listen address the running gateway uses, a change needs a restart
    pub running: Option<String>,
    pub done: Option<Finished>,
}

/// What the summary shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub address: String,
    pub fingerprint: String,
    pub user: String,
    pub password_changed: bool,
    pub restart_needed: bool,
    pub firewall_port: Option<u16>,
}

/// The ip of this machine on the network with the default route, as a suggestion.
/// A udp connect sends nothing, it only picks the interface.
pub fn suggested_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

impl Wizard {
    /// Filled in from what is there already, so running it again changes little.
    pub fn new(paths: &Paths, running: Option<String>) -> Self {
        let cfg = Config::load(&paths.config()).unwrap_or_default();
        let addr = cfg.listen_addr().ok();
        let network = addr.is_some_and(|a| !a.ip().is_loopback()) && cfg.remote_allowed();
        let ip = match addr {
            Some(a) if network => a.ip().to_string(),
            _ => suggested_ip().map(|i| i.to_string()).unwrap_or_default(),
        };
        let user = crate::users::Users::load(&paths.users())
            .ok()
            .and_then(|u| u.list.first().map(|u| u.name.clone()))
            .unwrap_or_default();
        Self {
            step: Step::Welcome,
            network,
            ip,
            allow_remote: network,
            port: addr.map_or(DEFAULT_PORT, |a| a.port()).to_string(),
            user,
            password: String::new(),
            again: String::new(),
            running,
            done: None,
        }
    }

    fn port_number(&self) -> Result<u16, String> {
        match self.port.trim().parse::<u16>() {
            Ok(p) if p > 0 => Ok(p),
            _ => Err("The port is a number from 1 to 65535".into()),
        }
    }

    fn ip_addr(&self) -> Result<IpAddr, String> {
        if !self.network {
            return Ok(IpAddr::V4(Ipv4Addr::LOCALHOST));
        }
        let text = self.ip.trim().trim_start_matches('[').trim_end_matches(']');
        let ip: IpAddr = text
            .parse()
            .map_err(|_| "Type the IP address of this machine, like 192.168.122.10".to_owned())?;
        if ip.is_loopback() {
            return Err("That is this machine only, pick \"Only this machine\" for it".into());
        }
        Ok(ip)
    }

    /// The `listen` value, [v6]:port for IPv6.
    pub fn listen(&self) -> Result<String, String> {
        Ok(SocketAddr::new(self.ip_addr()?, self.port_number()?).to_string())
    }

    /// What blocks Next on this step, if anything. `user_exists` comes from users.toml.
    pub fn check(&self, user_exists: bool) -> Result<(), String> {
        match self.step {
            Step::Address => {
                self.ip_addr()?;
                if self.network && !self.allow_remote {
                    return Err("Tick the box to allow connections from the network".into());
                }
                Ok(())
            }
            Step::Port => self.port_number().map(|_| ()),
            Step::User => {
                if !session::remote::proto::valid_user(&self.user) {
                    return Err(
                        "A user name is 1 to 32 of a-z, 0-9, dot, dash or underscore".into(),
                    );
                }
                // a existing user may keep its password
                if user_exists && self.password.is_empty() && self.again.is_empty() {
                    return Ok(());
                }
                crate::users::check_new_password(&self.password).map_err(|e| {
                    let t = format!("{e:#}");
                    let mut c = t.chars();
                    c.next()
                        .map(|f| f.to_uppercase().chain(c).collect())
                        .unwrap_or(t)
                })?;
                if self.password != self.again {
                    return Err("The two passwords are not the same".into());
                }
                Ok(())
            }
            Step::Welcome | Step::Browser | Step::Summary => Ok(()),
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn back(&mut self) {
        let i = self.step.index();
        if i > 0 && self.step != Step::Summary {
            self.step = Step::ALL[i - 1];
        }
    }

    /// Next step; from Browser this writes everything and goes to the summary.
    pub fn next(&mut self, paths: &Paths) -> Result<(), String> {
        let exists = apply::user_exists(paths, &self.user).unwrap_or(false);
        self.check(exists)?;
        match self.step {
            Step::Browser => {
                let done = self.finish(paths).map_err(|e| format!("{e:#}"))?;
                self.done = Some(done);
                self.step = Step::Summary;
            }
            Step::Summary => {}
            s => self.step = Step::ALL[s.index() + 1],
        }
        Ok(())
    }

    /// The same init and user add as the cli.
    fn finish(&mut self, paths: &Paths) -> Result<Finished> {
        let listen = self.listen().map_err(anyhow::Error::msg)?;
        let inited = apply::init(paths, Some(listen.clone()), Vec::new(), Some(self.network))?;
        let password_changed = !self.password.is_empty();
        if password_changed {
            apply::save_user(paths, &self.user, &self.password, UserMode::Either)?;
        }
        // not kept in memory longer than needed
        self.password.clear();
        self.again.clear();
        let addr = inited.cfg.listen_addr()?;
        let address = if addr.ip().is_unspecified() {
            suggested_ip().map_or(listen.clone(), |ip| {
                SocketAddr::new(ip, addr.port()).to_string()
            })
        } else {
            listen.clone()
        };
        Ok(Finished {
            address,
            fingerprint: inited.fingerprint,
            user: self.user.clone(),
            password_changed,
            restart_needed: self.running.as_ref().is_some_and(|r| *r != listen),
            firewall_port: (self.network && cfg!(windows)).then_some(addr.port()),
        })
    }
}

/// What the browser step says: which browsers are there and the Edge hint.
pub fn browser_lines(cfg: &Config) -> Vec<String> {
    let mut out = Vec::new();
    for kind in BrowserKind::ALL {
        out.push(match session::find_browser_kind(kind) {
            Some(p) => format!("{}: found ({})", kind.display(), p.display()),
            None => format!("{}: not found", kind.display()),
        });
    }
    match cfg.browser_choice().resolve() {
        Ok(p) => out.push(format!("\nThe gateway starts: {}", p.display())),
        Err(_) => out.push(
            "\nNo browser to start. Install Microsoft Edge (best for a managed Windows \
             machine), or pick another browser later in the tray under Browser."
                .into(),
        ),
    }
    if session::find_browser_kind(BrowserKind::Edge).is_some() {
        out.push(
            "\nTip: switch off \"Startup boost\" in Edge (Settings > System and performance). \
             With it on, an Edge that already runs in the background can take over the \
             sign-in window of the gateway."
                .into(),
        );
    }
    out
}

/// The block to copy into Kopermail.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn copy_text(f: &Finished) -> String {
    format!(
        "Address: {}\nFingerprint: {}\nUser: {}\n",
        f.address, f.fingerprint, f.user
    )
}

/// The summary: the exact values and the steps in Kopermail.
pub fn summary(f: &Finished) -> String {
    let mut t = format!(
        "In Kopermail, open Settings > Gateway and fill in:\n\n\
         Address:      {}\nFingerprint:  {}\nUser:         {}\nPassword:     {}\n\n\
         Then press Test connection, then Save, and switch on the accounts that should \
         sign in through this machine.",
        f.address,
        f.fingerprint,
        f.user,
        if f.password_changed {
            "the one you just set"
        } else {
            "the one you set before"
        },
    );
    if f.address.starts_with("127.") {
        t.push_str("\n\n127.0.0.1 only works for a Kopermail on this same machine.");
    }
    if let Some(port) = f.firewall_port {
        t.push_str(&format!(
            "\n\nThe Windows firewall blocks port {port} at first. Allow it once in an admin \
             PowerShell:\nNew-NetFirewallRule -DisplayName kopermail-gateway -Direction \
             Inbound -Protocol TCP -LocalPort {port} -Action Allow"
        ));
    }
    if f.restart_needed {
        t.push_str("\n\nThe address changed: quit the gateway in the tray and start it again.");
    }
    t
}

#[cfg(test)]
mod tests;
